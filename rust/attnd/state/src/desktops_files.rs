pub mod code_nav;
pub mod code_nav_setup;
pub mod desktop_tile_content;
pub mod empty_desktops;
pub mod files;
pub mod fs;
pub mod fs_watch;
pub mod home_gateway_files;
pub mod tile_documents;
pub mod tile_waits;
pub mod tilecontent;

use attn_documents::files::Cache;
use attn_protocol::{CalloutResultMessage, TileResultMessage};

use crate::daemon::app_requests::AppRequests;

pub struct DesktopsFiles {
    /// Held while tiles are looked up and changed, so that two callers do not open the same one.
    pub opening_tiles: tokio::sync::Mutex<()>,
    pub browser_pages: AppRequests<Result<String, String>>,
    pub callouts: AppRequests<Result<CalloutResultMessage, String>>,
    pub tile_requests: AppRequests<Result<TileResultMessage, String>>,
    pub tile_waits: tile_waits::TileWaits,
    pub code_nav_setups: code_nav_setup::CodeNavSetups,
    pub empty_desktops: empty_desktops::EmptyDesktopRemoval,
    pub stores: fs::FsStores,
    pub watches: fs_watch::FsWatches,
    pub tickets: files::FileTickets,
    pub cache: Cache,
    pub tile_documents: tile_documents::TileDocumentWatch,
    pub desktop_tiles: desktop_tile_content::DesktopTiles,
    pub code_nav: code_nav::CodeNavigation,
    /// Held while a phone's copy of a picture is made, so that only one takes that memory.
    pub phone_pictures: tokio::sync::Mutex<()>,
}
