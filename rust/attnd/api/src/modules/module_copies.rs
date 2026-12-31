use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::layouttree;
use attn_garden::layouttree::{Node, TileLeaf};
use attn_store::StoreError;

use crate::prelude::*;
use attnd_base::modules::module_copies::TILE_SHOWN;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Puts a tile at the end of a desktop's row, unless a tile there already shows the same. The answer is the tile, and
    /// whether it is new.
    async fn show_tile(
        &self,
        profile: &str,
        desktop: &str,
        mut tile: Node,
        shows: impl Fn(&TileLeaf) -> bool + Send + 'static,
    ) -> Result<(String, bool), HandlerError> {
        let shown = Arc::new(parking_lot::Mutex::new((String::new(), false)));
        let found = shown.clone();
        let edited = self.store.for_profile(profile);
        let edited = edited.edit_desktop_arrangement(desktop, move |mut desktop| {
            let mut leaves = layouttree::tile_leaves(&desktop.tree).into_iter();
            if let Some(leaf) = leaves.find(shows) {
                *found.lock() = (leaf.tile_id, false);
                return Err(StoreError::new(TILE_SHOWN));
            }
            if layouttree::has_leaf(&desktop.tree, &tile.tile_id) {
                let other = uuid::Uuid::new_v4().to_string();
                tile.tile_id = format!("{}-{}", tile.tile_id, &other[..8]);
            }
            *found.lock() = (tile.tile_id.clone(), true);
            let columns = layouttree::columns(&desktop.tree).into_iter().cloned();
            let columns = columns.chain([tile]).collect();
            desktop.tree =
                layouttree::from_columns(columns, || format!("split-{}", uuid::Uuid::new_v4()));
            Ok(desktop)
        });
        let edited = edited.await;
        let (tile_id, is_new) = shown.lock().clone();
        match edited {
            Ok(desktop) => {
                self.publish_arrangement_changed(desktop.profile_id.as_str())
                    .await;
                Ok((tile_id, true))
            }
            Err(_) if !tile_id.is_empty() && !is_new => Ok((tile_id, false)),
            Err(err) => Err(err.into()),
        }
    }
}
