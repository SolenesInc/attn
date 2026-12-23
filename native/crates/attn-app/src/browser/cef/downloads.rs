use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use attn_client::TileKey;
use cef::{
    BeforeDownloadCallback, Browser, CefString, DownloadItem, DownloadItemCallback,
    ImplBeforeDownloadCallback, ImplBrowser, ImplDownloadItem, ImplDownloadItemCallback,
};

use super::super::Heard;
use super::super::downloads::{
    Download, DownloadState, Unfinished, finish, interruption, note_unfinished, partial,
};
use super::super::mac::tell;
use super::pages::{self, Owner};
use super::run;

/// A download by its browser and Chromium's number for it.
type Key = (i32, u32);

struct Running {
    profile: String,
    folder: PathBuf,
    tile: TileKey,
    name: String,
    partial: PathBuf,
    callback: Option<DownloadItemCallback>,
}

thread_local! {
    static RUNNING: RefCell<HashMap<Key, Running>> = RefCell::new(HashMap::new());
}

/// Whether a browser still downloads: Chromium cancels its downloads as it closes.
pub(super) fn busy(browser: &Browser) -> bool {
    let id = browser.identifier();
    RUNNING.with_borrow(|running| running.keys().any(|(browser, _)| *browser == id))
}

/// Starts a download in the person's Downloads folder. Chromium asks again, with the same number,
/// when it starts one over that broke.
pub(super) fn begin(
    owner: Owner,
    browser: &Browser,
    item: &DownloadItem,
    suggested: &str,
    callback: &BeforeDownloadCallback,
) {
    let key = (browser.identifier(), item.id());
    let again = RUNNING.with_borrow(|running| Some(running.get(&key)?.partial.clone()));
    if let Some(partial) = again {
        return go_on(callback, &partial);
    }
    let (Some((profile, folder, tile)), Some(home)) = (owner.tile(), std::env::home_dir()) else {
        return;
    };
    let name = Path::new(suggested).file_name().map_or_else(
        || "download".into(),
        |name| name.to_string_lossy().into_owned(),
    );
    let partial = RUNNING.with_borrow(|all| {
        partial(&home.join("Downloads"), &name, |path| {
            all.values().any(|running| running.partial == path)
        })
    });
    let running = Running {
        profile,
        folder,
        tile,
        name,
        partial: partial.clone(),
        callback: None,
    };
    tell(Heard::Download(running.download(key.1, progress(item))));
    let folder = running.folder.clone();
    RUNNING.with_borrow_mut(|all| all.insert(key, running));
    note(&folder);
    owner.became_download(browser);
    go_on(callback, &partial);
}

fn go_on(callback: &BeforeDownloadCallback, partial: &Path) {
    let path = CefString::from(partial.to_string_lossy().as_ref());
    callback.cont(Some(&path), 0);
}

fn progress(item: &DownloadItem) -> DownloadState {
    DownloadState::Running {
        received: item.received_bytes(),
        total: Some(item.total_bytes()).filter(|total| *total > 0),
    }
}

pub(super) fn updated(
    browser: &Browser,
    item: &DownloadItem,
    callback: Option<&DownloadItemCallback>,
) {
    let key = (browser.identifier(), item.id());
    let at = CefString::from(&item.full_path()).to_string();
    let moved = RUNNING.with_borrow_mut(|all| {
        let running = all.get_mut(&key)?;
        running.callback = callback.cloned();
        let moved = !at.is_empty() && running.partial != Path::new(&at);
        if moved {
            running.partial = PathBuf::from(&at);
        }
        Some(moved.then(|| running.folder.clone()))
    });
    let Some(moved) = moved else {
        return;
    };
    if let Some(folder) = moved {
        note(&folder);
    }
    if item.is_in_progress() == 1 {
        let told = RUNNING.with_borrow(|all| all[&key].download(key.1, progress(item)));
        return tell(Heard::Download(told));
    }
    let Some(running) = RUNNING.with_borrow_mut(|all| all.remove(&key)) else {
        return;
    };
    let mut told = running.download(key.1, DownloadState::Cancelled);
    if item.is_complete() == 1 {
        match finish(&running.partial, &running.name) {
            Ok(path) => {
                if let Some(name) = path.file_name() {
                    told.name = name.to_string_lossy().into_owned();
                }
                told.state = DownloadState::Saved(path);
            }
            Err(why) => told.state = DownloadState::Failed(format!("{why}.")),
        }
    } else {
        let _ = std::fs::remove_file(&running.partial);
        if item.is_canceled() != 1 {
            told.state =
                DownloadState::Failed(interruption(item.interrupt_reason().get_raw() as i32));
        }
    }
    note(&running.folder);
    tell(Heard::Download(told));
    if !busy(browser) {
        let id = browser.identifier();
        run::after(0.0, move || pages::close_left(id));
    }
}

pub(super) fn cancel(profile: &str, id: u32) {
    let callback = RUNNING.with_borrow(|all| {
        (all.iter())
            .find(|((_, number), running)| *number == id && running.profile == profile)
            .and_then(|(_, running)| running.callback.clone())
    });
    if let Some(callback) = callback {
        callback.cancel();
    }
}

/// Stops every download as attn quits. Their notes stay for the next launch to tell.
pub(super) fn stop_all() {
    for running in RUNNING.take().into_values() {
        if let Some(callback) = running.callback {
            callback.cancel();
        }
    }
}

fn note(folder: &Path) {
    let unfinished: Vec<Unfinished> = RUNNING.with_borrow(|all| {
        (all.iter())
            .filter(|(_, running)| running.folder == folder)
            .map(|((_, id), running)| Unfinished {
                id: *id,
                desktop: running.tile.desktop.clone(),
                tile: running.tile.tile.clone(),
                name: running.name.clone(),
                partial: running.partial.clone(),
            })
            .collect()
    });
    note_unfinished(folder, &unfinished);
}

impl Running {
    fn download(&self, id: u32, state: DownloadState) -> Download {
        Download {
            profile: self.profile.clone(),
            id,
            tile: self.tile.clone(),
            name: self.name.clone(),
            state,
        }
    }
}
