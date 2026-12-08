//! The overview as it draws: the row in miniature, the strips around it and a line per tile that
//! needs the user and has a question.

use attn_client::Desktop;
use attn_ui::Tokens;
use attn_ui::blocks::{Miniature, Overview as Block, ShelfMember};
use rune::{El, Tx, el, memo};

use super::layout::{self, Column, Leaf, LeafKind, Node, Rows};
use super::overview::{self, Overview, Spot};
use crate::State;

/// Where the overview puts the shown row, in points from the layer's top left corner.
struct Arrangement {
    columns: Vec<Column>,
    on_screen: std::ops::Range<usize>,
    /// The points a column is drawn from.
    slot: (f32, f32),
    rows: Rows,
    /// The row's room.
    area: [f32; 4],
    above: List,
    below: List,
}

/// Where a list beside the row stands, `shown` points of its `height` tall.
#[derive(Clone, Copy)]
struct List {
    y: f32,
    shown: f32,
    height: f32,
}

struct Asking {
    leaf: String,
    member: ShelfMember,
    asks: String,
}

fn strips<'s>(
    state: &'s State,
    overview: &Overview,
    shown: &str,
) -> (Vec<&'s Desktop>, Vec<&'s Desktop>) {
    if overview.held_by().is_some() {
        return (Vec::new(), Vec::new());
    }
    let mut above = overview::ordered(state);
    let at = above.iter().position(|d| d.id == shown).unwrap_or(0);
    let below = above.split_off(above.len().min(at + 1));
    above.truncate(at);
    (above, below)
}

/// How much of two lists of these heights shows in `room`: each its half, and what the other
/// leaves of its own.
fn shares(above: f32, below: f32, room: f32) -> (f32, f32) {
    let above = above.min((room / 2.0).max(room - below));
    (above, below.min(room - above))
}

/// The gap a block of `height` takes with the room before the next one; none when empty.
fn with_gap(height: f32) -> f32 {
    if height > 0.0 {
        height + Block::GAP
    } else {
        0.0
    }
}

fn arrange(state: &State, overview: &Overview, desktop: &Desktop, lines: usize) -> Arrangement {
    let (columns, on_screen) = overview::row_of(state, desktop);
    let (w, h) = state.window.main_size;
    let (strips_above, strips_below) = strips(state, overview, &desktop.id);
    let before = strips_above.len();
    let after = strips_below.len() + usize::from(overview.held_by().is_none());
    let pad = Block::PADDING;
    let above = before as f32 * Block::STRIP_STEP;
    let below = with_gap(lines as f32 * Block::LINE) + after as f32 * Block::STRIP_STEP;
    let gaps = with_gap(above) - above + with_gap(below) - below;
    let room = (h - 2.0 * pad - gaps).max(0.0);
    let (above_shown, below_shown) = shares(above, below, room / 2.0);
    let area = [
        pad,
        pad + with_gap(above_shown),
        (w - crate::shell::dock_width(state) - 2.0 * pad).max(0.0),
        room - above_shown - below_shown,
    ];
    let slot = (w / on_screen.len().max(1) as f32, h);
    let rows = if columns.is_empty() || w <= 0.0 || h <= 0.0 {
        Rows::default()
    } else {
        layout::rows(columns.len(), slot, (area[2], area[3]))
    };
    Arrangement {
        columns,
        on_screen,
        slot,
        rows,
        area,
        above: List {
            y: pad,
            shown: above_shown,
            height: above,
        },
        below: List {
            y: area[1] + area[3] + Block::GAP,
            shown: below_shown,
            height: below,
        },
    }
}

fn asking(state: &State, desktop: &Desktop) -> Vec<Asking> {
    let facts = &state.facts;
    let (columns, _) = overview::row_of(state, desktop);
    let Some(tree) = desktop.tree() else {
        return Vec::new();
    };
    let unseen = state.window.desk.row(&desktop.id).unseen;
    columns
        .iter()
        .flat_map(|c| &c.leaf_ids)
        .filter_map(|leaf| {
            let member = super::shelf::member(
                desktop,
                facts,
                (Some(&state.window.garden), Some(&state.notebook)),
                tree,
                &unseen,
                leaf,
            );
            let pane = super::view::pane_of(desktop, leaf).filter(|_| member.needs_user())?;
            let session = facts.sessions.iter().find(|s| s.id == pane.session_id)?;
            let ask = crate::asks::chip_of(facts, session)?;
            let asks = match ask.more {
                0 => ask.subject,
                more => format!("{} and {more} more", ask.subject),
            };
            Some(Asking {
                leaf: leaf.clone(),
                member,
                asks,
            })
        })
        .collect()
}

/// The terminals the open overview shows and the scale it draws them at.
pub(crate) fn miniatures(state: &State) -> Option<(Vec<String>, f32)> {
    let overview = overview::open(state)?;
    let desktop = overview::desktop_of(state, &overview.at().desktop)?;
    let scale = arrange(state, overview, desktop, asking(state, desktop).len())
        .rows
        .scale;
    let terminals = (desktop.panes.iter())
        .filter_map(|p| p.terminal().map(str::to_owned))
        .collect();
    (scale > 0.0).then_some((terminals, scale))
}

pub(crate) fn view(state: &State, t: &Tokens) -> Option<El> {
    let overview = overview::open(state)?;
    let layer = Block::layer(overview::LAYER, t)
        .role("listbox")
        .label("Desktop overview")
        .focusable(true)
        .no_focus_ring()
        .on_press_tx(overview::dismiss);
    let Some(desktop) = overview::desktop_of(state, &overview.at().desktop) else {
        return Some(layer);
    };
    let asking = asking(state, desktop);
    let placed = arrange(state, overview, desktop, asking.len());
    let layer = match &overview.at().leaf {
        Some(leaf) => layer.active_descendant(miniature_key(leaf)),
        None => layer,
    };
    let (row, bars) = row(state, overview, desktop, &placed, t);
    let (desktops_above, desktops_below) = strips(state, overview, &desktop.id);
    let row_w = placed.area[2];
    let at = |y: f32, e: El| el().absolute(0.0, y).w_full().child(e);
    let step = |i: usize| i as f32 * Block::STRIP_STEP;
    let below_lines = with_gap(asking.len() as f32 * Block::LINE);
    let strips_above = desktops_above
        .iter()
        .enumerate()
        .map(|(i, d)| at(step(i), strip(state, d, t)));
    let strips_below = desktops_below
        .iter()
        .enumerate()
        .map(|(i, d)| at(below_lines + step(i), strip(state, d, t)));
    let new = overview.held_by().is_none().then(|| {
        at(
            below_lines + step(desktops_below.len()),
            Block::new_desktop("overview.new", t).on_press_tx(overview::create),
        )
    });
    let lines = asking.iter().enumerate().map(|(i, n)| {
        let spot = spot(desktop, &n.leaf);
        let line = Block::line(format!("overview.line.{}", n.leaf), &n.member, &n.asks, t)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                overview::land(state, spot.clone(), tx)
            });
        at(i as f32 * Block::LINE, line)
    });
    let empty = placed
        .columns
        .is_empty()
        .then(|| Block::empty(placed.area, t));
    let List { y, shown, height } = placed.above;
    let above = (height > 0.0).then(|| {
        let rect = [Block::PADDING, y, row_w, shown];
        Block::above("overview.above".to_owned(), rect, height, strips_above, t)
    });
    let List { y, shown, height } = placed.below;
    let below = (height > 0.0).then(|| {
        let rect = [Block::PADDING, y, row_w, shown];
        let listed = lines.chain(strips_below).chain(new);
        Block::below("overview.below".to_owned(), rect, height, listed, t)
    });
    Some(
        layer
            .children(above)
            .children(row)
            .children(bars)
            .children(empty)
            .children(below),
    )
}

pub(crate) fn miniature_key(leaf: &str) -> String {
    format!("overview.miniature.{leaf}")
}

fn spot(desktop: &Desktop, leaf: &str) -> Spot {
    Spot {
        desktop: desktop.id.clone(),
        leaf: Some(leaf.to_owned()),
    }
}

fn row(
    state: &State,
    overview: &Overview,
    desktop: &Desktop,
    placed: &Arrangement,
    t: &Tokens,
) -> (Vec<El>, Vec<El>) {
    let Some(tree) = desktop.tree() else {
        return (Vec::new(), Vec::new());
    };
    let unseen = state.window.desk.row(&desktop.id).unseen;
    let scale = placed.rows.scale;
    let mut columns = Vec::new();
    let mut bars = Vec::new();
    for (i, (column, slot)) in placed.columns.iter().zip(&placed.rows.slots).enumerate() {
        let [x, y, w, h] = *slot;
        let rect = [placed.area[0] + x, placed.area[1] + y, w, h];
        let on_screen = placed.on_screen.contains(&i);
        let inside = layout::place(&column.node, placed.slot, 0.0, &|split| {
            let shown = state.window.desk.ratios.get(&split.id);
            shown.map_or(split.ratio, |o| o.ratio)
        });
        let tiles = inside.leaves.iter().filter_map(|(id, at)| {
            let Some(Node::Leaf(leaf)) = tree.find_leaf(id) else {
                return None;
            };
            let member = super::shelf::member(
                desktop,
                &state.facts,
                (Some(&state.window.garden), Some(&state.notebook)),
                tree,
                &unseen,
                id,
            );
            let highlighted = overview.at().leaf.as_deref() == Some(id.as_str());
            let full = (at[2], at[3] - Miniature::HEADER);
            let picture = picture(state, desktop, leaf, &member, full, scale, t);
            let here = spot(desktop, id);
            let said = [
                (highlighted, "highlighted"),
                (on_screen, "on screen"),
                (member.needs_user(), "needs you"),
            ];
            let said: Vec<&str> = said.iter().filter(|(is, _)| *is).map(|(_, w)| *w).collect();
            let key = miniature_key(id);
            let at = at.map(|points| points * scale);
            let outline = format!("{key}.outline");
            let outline = Miniature::outline(outline, &member, highlighted, at, (w, h), t);
            let tile = Miniature::tile(key, &member, highlighted, at, scale, picture, t)
                .a11y_value(said.join(", "))
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    overview::land(state, here.clone(), tx)
                });
            Some((tile, outline))
        });
        let (tiles, outlines): (Vec<_>, Vec<_>) = tiles.unzip();
        let outlines = outlines.into_iter().flatten();
        let key = format!("overview.column.{}", column.first());
        columns.push(Block::column(key.clone(), rect, tiles, outlines, t));
        if on_screen {
            bars.push(Block::on_screen(format!("{key}.on_screen"), rect, t));
        }
    }
    (columns, bars)
}

/// What a miniature shows under its label: a terminal's screen, the document or seed of the
/// current desktop, or a card.
fn picture(
    state: &State,
    desktop: &Desktop,
    leaf: &Leaf,
    member: &ShelfMember,
    full: (f32, f32),
    scale: f32,
    t: &Tokens,
) -> El {
    let key = miniature_key(&leaf.id);
    let current = state
        .facts
        .current_desktop()
        .is_some_and(|d| d.id == desktop.id);
    let drawn = match &leaf.kind {
        LeafKind::Pane => super::view::pane_of(desktop, &leaf.id)
            .and_then(|pane| pane.terminal())
            .filter(|runtime| state.terminals.pictured(runtime))
            .map(|runtime| {
                let scheme = crate::color_scheme(&state.facts.settings);
                let ground = attn_ui::colors::rgb(scheme.colors(t.dark).terminal.bg);
                let screen = el()
                    .key(format!("{key}.screen"))
                    .effect(crate::terminal::miniature_mark(runtime));
                Miniature::screen(screen, ground)
            }),
        LeafKind::Tile { kind, params, .. } if current => {
            let body = match kind.as_str() {
                "markdown" => document(state, desktop, &leaf.id, full.0, t),
                "seed" => Some(seed(state, desktop, &leaf.id, params.as_deref(), t)),
                _ => None,
            };
            body.map(|body| Miniature::body(body, full, scale, t))
        }
        LeafKind::Tile { .. } => None,
    };
    match drawn {
        Some(drawn) => drawn.key(format!("{key}.picture")),
        None => Miniature::card(member.icon.clone(), &member.name, t).key(format!("{key}.card")),
    }
}

fn document(state: &State, desktop: &Desktop, leaf: &str, width: f32, t: &Tokens) -> Option<El> {
    let key = attn_client::TileKey {
        desktop: desktop.id.clone(),
        tile: leaf.to_owned(),
    };
    let view = format!("{}.document", miniature_key(leaf));
    let content = state.facts.tile_contents.get(&key)?;
    crate::markdown::still(
        view,
        width,
        content,
        (&state.pictures, &state.readings.ids),
        t,
    )
}

fn seed(state: &State, desktop: &Desktop, leaf: &str, params: Option<&str>, t: &Tokens) -> El {
    let reads = crate::garden::TileReads::of(state);
    let version = (
        (
            std::sync::Arc::as_ptr(&state.facts.garden) as usize,
            state.window.garden.revision,
            std::sync::Arc::as_ptr(&state.facts.sessions) as usize,
        ),
        (state.pictures.revision, state.readings.revision),
        (state.window.now_ms / 60_000, reads.zoom.to_bits(), *t),
    );
    let tile = miniature_key(leaf);
    memo(format!("{tile}.seed"), version, || {
        let id = params.unwrap_or("");
        crate::garden::tile_body(&desktop.id, &tile, id, &reads, None, t)
    })
}

fn strip(state: &State, desktop: &Desktop, t: &Tokens) -> El {
    let facts = &state.facts;
    let (columns, _) = overview::row_of(state, desktop);
    let unseen = state.window.desk.row(&desktop.id).unseen;
    let members: Vec<Vec<ShelfMember>> = desktop.tree().map_or_else(Vec::new, |tree| {
        let member = |leaf: &String| {
            super::shelf::member(
                desktop,
                facts,
                (Some(&state.window.garden), Some(&state.notebook)),
                tree,
                &unseen,
                leaf,
            )
        };
        columns
            .iter()
            .map(|c| c.leaf_ids.iter().map(member).collect())
            .collect()
    });
    let waiting = members.iter().flatten().filter(|m| m.needs_user()).count();
    let id = desktop.id.clone();
    Block::strip(
        format!("overview.strip.{id}"),
        desktop.shortcut_slot.map(|slot| slot.to_string()),
        &crate::sidebar::model::desktop_title(desktop, &facts.desktops),
        &members,
        &counted(members.len(), waiting),
        t,
    )
    .on_press_tx(move |state: &mut State, tx: &mut Tx| overview::preview(state, &id, tx))
}

fn counted(columns: usize, waiting: usize) -> String {
    let columns = match columns {
        1 => "1 column".to_owned(),
        n => format!("{n} columns"),
    };
    match waiting {
        0 => columns,
        1 => format!("{columns}, 1 waits"),
        n => format!("{columns}, {n} wait"),
    }
}
