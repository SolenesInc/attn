//! The accordion stack: every tile of a stack but the one used last folds to its header's one
//! line, and the open tile takes the rest of the stack's height.

use attn_client::layout::{self, Column, Direction, Node, Placement};
use attn_protocol::DesktopSetAccordionMessage;
use attn_ui::blocks::TileHeader;
use rune::Tx;

use crate::State;
use crate::requests::Refused;

/// Where a folded tile lies: its header's one line, inside the gap the softer look draws around
/// a tile.
fn folded_place() -> f32 {
    TileHeader::folded_height() + super::tile_look::SOFT_GAP
}

/// The tiles of `rendered` that fold: in each accordion stack, every tile but the one used last
/// by `focus_order`.
pub(super) fn folded(rendered: &Node, focus_order: &[String]) -> Vec<String> {
    layout::read_row(rendered)
        .iter()
        .filter(|c| folds(c))
        .flat_map(|c| {
            let open = c.last_used(focus_order);
            c.leaf_ids.iter().filter(move |l| *l != open).cloned()
        })
        .collect()
}

/// Lays each accordion stack of `rendered` out with its `folded` tiles one line tall where they
/// stand and its open tile in the rest of its height, with no dividers between them.
pub(super) fn fold(placed: &mut Placement, rendered: &Node, folded: &[String]) {
    for column in layout::read_row(rendered).iter().filter(|c| folds(c)) {
        let rects: Vec<[f32; 4]> = column
            .leaf_ids
            .iter()
            .filter_map(|id| placed.leaves.iter().find(|(l, _)| l == id).map(|(_, r)| *r))
            .collect();
        let (Some(first), Some(last)) = (rects.first(), rects.last()) else {
            continue;
        };
        if rects.len() != column.leaf_ids.len() {
            continue;
        }
        let bar = folded_place();
        let shut = column
            .leaf_ids
            .iter()
            .filter(|l| folded.contains(l))
            .count();
        let open = (last[1] + last[3] - first[1] - bar * shut as f32).max(0.0);
        let mut y = first[1];
        for id in &column.leaf_ids {
            let height = if folded.contains(id) { bar } else { open };
            if let Some((_, rect)) = placed.leaves.iter_mut().find(|(l, _)| l == id) {
                *rect = [rect[0], y, rect[2], height];
            }
            y += height;
        }
        let splits = super::divider::stack_splits(&column.node);
        placed.splits.retain(|s| !splits.contains(&s.id));
    }
}

fn folds(column: &Column) -> bool {
    column.accordion && column.leaf_ids.len() > 1 && stacked(&column.node)
}

fn stacked(node: &Node) -> bool {
    match node {
        Node::Leaf(_) => true,
        Node::Split(split) => {
            split.direction == Direction::Horizontal && split.children.iter().all(stacked)
        }
    }
}

/// Turns the accordion on or off for the active tile's stack; a tile alone in its column says
/// it is not in a stack.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if super::shown_alone(state).is_some() {
        return;
    }
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let stack = desktop
        .tree()
        .and_then(|tree| tree.main())
        .and_then(|tree| layout::read_row(&tree).into_iter().find(|c| c.holds(&leaf)))
        .filter(|c| c.leaf_ids.len() > 1);
    let Some(stack) = stack else {
        state
            .window
            .notify("This tile is not in a stack.".into(), tx);
        return;
    };
    let desktop_id = desktop.id.clone();
    set(state, &desktop_id, &leaf, !stack.accordion, tx);
}

/// Turns the accordion of `leaf`'s stack on `desktop` on or off.
pub(super) fn set(state: &mut State, desktop: &str, leaf: &str, on: bool, tx: &mut Tx) {
    let (desktop_id, leaf_id) = (desktop.to_owned(), leaf.to_owned());
    state.act(
        |request_id| DesktopSetAccordionMessage {
            request_id,
            desktop_id,
            leaf_id,
            on,
            ..DesktopSetAccordionMessage::new()
        },
        Refused::Prefixed("Could not fold that stack"),
        |_, _, _| {},
        tx,
    );
}
