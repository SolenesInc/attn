use attn_garden::layouttree::TILE_KIND_MODULE;

/// The file that a tile shows, on the machine that has it. No host is this machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct TileDocument {
    pub host: String,
    pub path: String,
    /// Empty while only the file matters, not who reads it.
    pub profile_id: String,
    /// Shown by an editor tile, which takes larger files.
    pub editor: bool,
}
