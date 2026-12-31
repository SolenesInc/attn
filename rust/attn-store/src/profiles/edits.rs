use attn_garden::layouttree::{self, Node, TileWindow};
use attn_garden::profiles::Desktop;
use attn_protocol::ProfileErrorCode;
use attn_rt::golang::{float, quote};

use super::refused;
use crate::error::{Result, StoreError};
use crate::store::Store;

pub(super) fn no_leaf(leaf_id: &str, desktop_id: &str) -> StoreError {
    let reason = format!(
        "leaf {} does not belong to desktop {desktop_id}",
        quote(leaf_id)
    );
    refused(ProfileErrorCode::NotFound, reason)
}

/// The desktop without the leaf and its pane, or None when the leaf is not on it.
pub(super) fn without_leaf(mut desktop: Desktop, leaf_id: &str) -> Option<Desktop> {
    desktop.tree = layouttree::remove(&desktop.tree, leaf_id)?;
    desktop.panes.retain(|pane| pane.pane_id != leaf_id);
    Some(desktop)
}

impl Store {
    async fn edit_tree(
        &self,
        desktop_id: &str,
        edit: impl FnOnce(&Node) -> Result<Node> + Send + 'static,
    ) -> Result<Desktop> {
        let change = move |desktop: Desktop| {
            let tree = edit(&desktop.tree)?;
            Ok::<_, StoreError>(Desktop { tree, ..desktop })
        };
        self.edit_desktop_arrangement(desktop_id, change).await
    }

    pub(crate) async fn remove_leaf(&self, desktop_id: &str, leaf_id: &str) -> Result<Desktop> {
        let (on, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let remove = move |desktop| without_leaf(desktop, &leaf).ok_or_else(|| no_leaf(&leaf, &on));
        self.edit_desktop_arrangement(desktop_id, remove).await
    }

    /// 0 cols clear the width that the leaf's column was given.
    pub(crate) async fn set_desktop_wanted_width(
        &self,
        desktop_id: &str,
        leaf_id: &str,
        cols: i64,
        area_cols: i64,
    ) -> Result<Desktop> {
        if cols < 0 {
            let reason = format!(
                "wanted width {cols} for leaf {} is negative; send a width in cols, or 0 to clear it",
                quote(leaf_id)
            );
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        let (on, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let set = move |tree: &Node| {
            let mut traits = layouttree::column_traits_of(tree, &leaf);
            (traits.wanted_cols, traits.wanted_area_cols) = (cols, area_cols);
            layouttree::set_column_traits(tree, &leaf, traits).ok_or_else(|| no_leaf(&leaf, &on))
        };
        self.edit_tree(desktop_id, set).await
    }

    pub(crate) async fn set_desktop_accordion(
        &self,
        desktop_id: &str,
        leaf_id: &str,
        on: bool,
    ) -> Result<Desktop> {
        let (desktop, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let set = move |tree: &Node| {
            let at = layouttree::column_of(tree, &leaf).ok_or_else(|| no_leaf(&leaf, &desktop))?;
            if on && layouttree::leaf_ids(layouttree::columns(tree)[at]).len() < 2 {
                let reason = format!(
                    "leaf {} is not in a stack on desktop {desktop}",
                    quote(&leaf)
                );
                return Err(refused(ProfileErrorCode::Invalid, reason));
            }
            let mut traits = layouttree::column_traits_of(tree, &leaf);
            traits.accordion = on;
            layouttree::set_column_traits(tree, &leaf, traits)
                .ok_or_else(|| no_leaf(&leaf, &desktop))
        };
        self.edit_tree(desktop_id, set).await
    }

    pub(crate) async fn pop_out_leaf(
        &self,
        desktop_id: &str,
        leaf_id: &str,
        frame: TileWindow,
    ) -> Result<Desktop> {
        let (width, height) = (frame.width, frame.height);
        if !(width > 0.0 && height > 0.0) {
            let reason = format!(
                "tile window frame for leaf {} is {}x{}; send a width and height above 0",
                quote(leaf_id),
                float(width),
                float(height)
            );
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        let (on, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let pop_out = move |tree: &Node| {
            layouttree::pop_out(tree, &leaf, frame).ok_or_else(|| no_leaf(&leaf, &on))
        };
        self.edit_tree(desktop_id, pop_out).await
    }

    pub(crate) async fn bring_back_leaf(&self, desktop_id: &str, leaf_id: &str) -> Result<Desktop> {
        let (on, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let bring_back = move |tree: &Node| {
            layouttree::bring_back(tree, &leaf).ok_or_else(|| no_leaf(&leaf, &on))
        };
        self.edit_tree(desktop_id, bring_back).await
    }

    /// 0 lets the split find its ratio again.
    pub(crate) async fn set_desktop_split_ratio(
        &self,
        desktop_id: &str,
        split_id: &str,
        ratio: f64,
    ) -> Result<Desktop> {
        let (on, split) = (desktop_id.to_string(), split_id.to_string());
        let set = move |tree: &Node| {
            layouttree::set_split_ratio(tree, &split, ratio).ok_or_else(|| {
                let reason = format!("split {} does not belong to desktop {on}", quote(&split));
                refused(ProfileErrorCode::NotFound, reason)
            })
        };
        self.edit_tree(desktop_id, set).await
    }

    pub(crate) async fn move_leaf_in_stack(
        &self,
        desktop_id: &str,
        leaf_id: &str,
        down: bool,
    ) -> Result<Desktop> {
        let (on, leaf) = (desktop_id.to_string(), leaf_id.to_string());
        let shift = move |tree: &Node| {
            layouttree::move_in_stack(tree, &leaf, down).ok_or_else(|| {
                let neighbour = if down { "below" } else { "above" };
                let reason = format!(
                    "leaf {} has no tile {neighbour} it in its stack on desktop {on}",
                    quote(&leaf)
                );
                refused(ProfileErrorCode::Invalid, reason)
            })
        };
        self.edit_tree(desktop_id, shift).await
    }
}
