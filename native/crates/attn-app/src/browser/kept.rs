use std::collections::HashSet;
use std::path::{Path, PathBuf};

use attn_client::TileKey;
use sha2::{Digest, Sha256};

pub(super) const FOLDER: &str = "attn-session-storage";

pub(super) fn file(folder: &Path, tile: &TileKey) -> PathBuf {
    let name = Sha256::digest(format!("{}\n{}", tile.desktop, tile.tile));
    folder.join(FOLDER).join(format!("{name:x}.json"))
}

/// Drops what tiles other than `tiles` left in a Chromium profile's folder. A new tile can have a
/// closed one's id, so it would read what that one kept.
pub(super) fn keep_only(folder: &Path, tiles: &[TileKey]) {
    let Ok(left) = std::fs::read_dir(folder.join(FOLDER)) else {
        return;
    };
    let kept: HashSet<PathBuf> = tiles.iter().map(|tile| file(folder, tile)).collect();
    for path in left.flatten().map(|entry| entry.path()) {
        if !kept.contains(&path)
            && let Err(why) = std::fs::remove_file(&path)
        {
            eprintln!("attn-app: cannot remove {}: {why}", path.display());
        }
    }
}
