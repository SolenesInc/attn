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
//! - Says something through one: `desktops_files.tile_waits.said` answers who waits with `attn tile wait`.
//! - Opens files with one: once the screens of a module change, `send_file_openers` tells the apps.
//! - What the params of a kind of tile may be is in `tile_kinds.rs`. A kind of a feature's own names one function there
//!   that checks new params, and one that decides whether an open tile may change them.
//! - A client that asks for any of these gets its answer from `run_profile_action`: the arrangement first, then the result,
//!   and only then does everybody else hear of the change.

mod agent_tiles;
mod arrange_commands;
mod browser;
mod caller_paths;
mod callouts;
mod code_nav;
mod code_nav_setup;
mod commands_browser;
pub mod desktop_tile_content;
mod desktop_tiles;
mod desktops;
mod empty_desktops;
mod file_bring;
mod file_copies;
mod file_openers;
mod files;
mod fs;
mod fs_index;
mod fs_watch;
mod home_desktop;
mod home_gateway_file_comments;
mod home_gateway_files;
mod home_gateway_notebook;
mod home_gateway_session_files;
mod notebooks_of_others;
mod plan_reviews;
mod prelude;
mod review;
mod tile_commands;
mod tile_documents;
mod tile_kinds;
mod tile_requests;
mod tile_subjects;
mod tile_waits;
mod tilecontent;
mod ws_picker;

use std::path::Path;
use std::sync::Weak;

use attn_garden::profiles;
use attn_protocol::ProfileErrorCode;
use attn_rt::Clock;
use attn_store::{Store, StoreError};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::desktops_files::DesktopsFiles;

#[methods]
impl DesktopsFiles {
    pub fn new(
        daemon: Weak<Daemon>,
        data_root: &Path,
        clock: Clock,
        store: Store,
    ) -> DesktopsFiles {
        DesktopsFiles {
            opening_tiles: Default::default(),
            browser_pages: Default::default(),
            callouts: Default::default(),
            tile_requests: Default::default(),
            tile_waits: Default::default(),
            code_nav_setups: Default::default(),
            empty_desktops: Default::default(),
            stores: Default::default(),
            watches: Default::default(),
            tickets: Default::default(),
            tile_documents: Default::default(),
            desktop_tiles: Default::default(),
            phone_pictures: Default::default(),
            code_nav: attnd_state::desktops_files::code_nav::CodeNavigation::new(
                daemon,
                clock.clone(),
                &data_root.to_string_lossy(),
            ),
            cache: file_bring::new_file_cache(data_root, clock, store),
        }
    }
}

fn refused(code: ProfileErrorCode, reason: impl Into<String>) -> StoreError {
    profiles::Error::new(code, reason).into()
}

/// Why everyone may send the answer of a request.
const ANSWERS_A_REQUEST: &str = "request-correlated reply from the connected app";

pub fn register(f: &mut Features) {
    desktops::register(f);
    desktop_tiles::register(f);
    arrange_commands::register(f);
    browser::register(f);
    caller_paths::register(f);
    callouts::register(f);
    code_nav::register(f);
    code_nav_setup::register(f);
    commands_browser::register(f);
    desktop_tile_content::register(f);
    empty_desktops::register(f);
    file_bring::register(f);
    file_copies::register(f);
    file_openers::register(f);
    files::register(f);
    fs::register(f);
    fs_index::register(f);
    fs_watch::register(f);
    home_desktop::register(f);
    home_gateway_files::register(f);
    home_gateway_file_comments::register(f);
    home_gateway_notebook::register(f);
    home_gateway_session_files::register(f);
    plan_reviews::register(f);
    review::register(f);
    tile_commands::register(f);
    tile_documents::register(f);
    tile_requests::register(f);
    tile_waits::register(f);
    tilecontent::register(f);
    ws_picker::register(f);
    f.client_gone(|d, client| async move {
        let asked = &d.desktops_files;
        let host_gone = || Err("the in-app browser host disconnected".into());
        asked.browser_pages.fail_for(&client, host_gone);
        let app_gone = "the attn app disconnected";
        asked.callouts.fail_for(&client, || Err(app_gone.into()));
        asked
            .tile_requests
            .fail_for(&client, || Err(app_gone.into()));
    });
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::desktops_files::DesktopsFilesInterfaceTable =
    attnd_api::provide_desktops_files!();
