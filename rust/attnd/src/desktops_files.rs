//! Desktops, the tiles on them, and the files that tiles show.
//!
//! How another feature, such as the modules, works with a tile. The arrangement in the store is the only record of what is
//! open: a feature keeps no list of its own tiles, and reads them from the desktops when it needs them.
//!
//! - Opens one: build a `DesktopTileDock`, pass it through `resolved_desktop_tile_dock`, which checks the params and the
//!   session, then put it on the desktop with `dock_tile_on_desktop` inside the store's `edit_desktop_arrangement`, and
//!   call `publish_arrangement_changed`. Docking a tile that the desktop has already moves it and keeps what it carries.
//! - Changes one: `layouttree::update_tile_params` inside `edit_desktop_arrangement`, then
//!   `publish_arrangement_changed`. The edit gets the arrangement as it is at that moment, so nothing read before is
//!   written back.
//! - Closes one: `remove_tile`, then `publish_arrangement_changed`. It tells the surfaces of a tile that showed one.
//! - What the params of a kind of tile may be is in `tile_kinds.rs`. A kind of a feature's own names one function there
//!   that checks new params, and one that decides whether an open tile may change them.
//! - A client that asks for any of these gets its answer from `run_profile_action`: the arrangement first, then the result,
//!   and only then does everybody else hear of the change.

mod awaited;
mod browser;
mod desktop_tiles;
mod desktops;
mod empty_desktops;
mod home_desktop;
mod tile_kinds;
mod tile_subjects;
mod tilecontent;
mod unconverted;

use attn_garden::profiles::{self, Code};
use attn_store::StoreError;
pub use awaited::FolderOnDisk;

use crate::daemon::Features;
pub use awaited::WatchedFolders;

#[derive(Default)]
pub struct DesktopsFiles {
    empty_desktops: empty_desktops::EmptyDesktopRemoval,
}

fn refused(code: Code, reason: impl Into<String>) -> StoreError {
    profiles::Error::new(code, reason).into()
}

/// Registers a command that `run_profile_action` answers, with the check of its scope. A refusal of it is an answer of the
/// same shape.
macro_rules! profile_action {
    ($f:expr, $handler:path, $recovery:ident, |$d:ident, $profile:ident, $m:ident: $message:ty| $check:expr) => {
        $f.commands.app(
            $handler,
            attn_rt::receive::Holds,
            attn_rt::receive::within_profile(
                |$d: &$crate::daemon::Daemon, $profile, $m: &$message| Box::pin($check),
            ),
            attn_rt::receive::Recovery::$recovery,
            attn_rt::receive::Rules {
                refuses: Some(|d, client, m: &$message, refusal| {
                    d.refuse_profile_action(client, &m.cmd, &m.request_id, refusal)
                }),
                ..attn_rt::receive::Rules::default()
            },
        )
    };
}
use profile_action;

pub fn register(f: &mut Features) {
    desktops::register(f);
    desktop_tiles::register(f);
    empty_desktops::register(f);
    home_desktop::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
