use attn_garden::layouttree::{
    self, Node, TILE_KIND_MARKDOWN, TILE_KIND_NOTEBOOK, TILE_KIND_VIDEO,
};
use attn_garden::profiles::Desktop;
use attn_rt::{gojson, golang};
use attn_store::StoreError;
use serde::Serialize;

use super::tile_subjects::notebook_file_of;
use crate::daemon::Daemon;

/// The file that a tile shows, on the machine that has it. No host is this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TileDocument {
    pub host: String,
    pub path: String,
}

gojson::from_json! {
    #[derive(Serialize)]
    struct LocatedTileDocument {
        #[serde(skip_serializing_if = "String::is_empty")]
        host: String,
        path: String,
    }
}
gojson::to_json!(LocatedTileDocument);

impl Daemon {
    pub(super) fn file_tile_document(&self, params: &str) -> Result<TileDocument, String> {
        let params = params.trim();
        if params.is_empty() {
            return Err("the tile needs the path of its file in tile_params".into());
        }
        if !params.starts_with('{') {
            return Ok(TileDocument {
                host: String::new(),
                path: params.into(),
            });
        }
        let located: Option<LocatedTileDocument> = gojson::read(params.as_bytes());
        let located = located.filter(|located| !located.path.is_empty());
        let located = located.ok_or_else(|| {
            format!("tile_params {params} are neither a path nor {{\"path\", ...}}")
        })?;
        Ok(TileDocument {
            host: self.machine_for(&located.host).outpost().into(),
            path: located.path,
        })
    }

    /// The desktop keeps the machine of a file by its id, so that the file stays the same one when the home moves.
    pub(super) fn stored_tile_params(&self, document: &TileDocument) -> String {
        let located = LocatedTileDocument {
            host: self.machine_for(&document.host).id().into(),
            path: document.path.clone(),
        };
        golang::json(&located).unwrap_or_default()
    }

    /// Shows the file at its new path in the tiles that show it.
    pub async fn move_file_tiles(
        &self,
        profile: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StoreError> {
        let _opening = self.desktops_files.opening_tiles.lock().await;
        let store = self.store.for_profile(profile);
        let (_, desktops) = store.arrangement().await?;
        let shown = self.file_tile_document(from).ok();
        let params = self.stored_tile_params(&TileDocument {
            host: String::new(),
            path: to.into(),
        });
        let mut moved = false;
        for desktop in desktops {
            for leaf in layouttree::tile_leaves(&desktop.tree) {
                let shows = self.file_tile_document(&leaf.tile_params).ok();
                if leaf.tile_kind != TILE_KIND_MARKDOWN || shows.is_none() || shows != shown {
                    continue;
                }
                let params = params.clone();
                let show = move |desktop: Desktop| {
                    let tree =
                        layouttree::update_tile_params(&desktop.tree, &leaf.tile_id, &params);
                    let tree = tree.unwrap_or_else(|| desktop.tree.clone());
                    Ok::<_, StoreError>(Desktop { tree, ..desktop })
                };
                store.edit_desktop_arrangement(&desktop.id, show).await?;
                moved = true;
            }
        }
        if moved {
            self.publish_arrangement_changed(profile).await;
        }
        Ok(())
    }

    /// The app gets the path alone for a file of this machine.
    fn wire_tile_params(&self, document: &TileDocument) -> String {
        if document.host.is_empty() {
            return document.path.clone();
        }
        self.stored_tile_params(document)
    }

    pub fn wire_tree(&self, mut tree: Node) -> Node {
        for leaf in layouttree::tile_leaves(&tree) {
            let params = match leaf.tile_kind.as_str() {
                TILE_KIND_MARKDOWN | TILE_KIND_VIDEO => {
                    let document = self.file_tile_document(&leaf.tile_params);
                    document
                        .ok()
                        .map(|document| self.wire_tile_params(&document))
                }
                TILE_KIND_NOTEBOOK => {
                    let shown = Some(notebook_file_of(&leaf.tile_params));
                    let elsewhere = shown.filter(|shown| !shown.host.is_empty());
                    elsewhere.and_then(|shown| self.located_notebook_params(shown).ok())
                }
                _ => None,
            };
            let updated = params
                .and_then(|params| layouttree::update_tile_params(&tree, &leaf.tile_id, &params));
            tree = updated.unwrap_or(tree);
        }
        tree
    }
}
