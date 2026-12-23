use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use attn_client::TileKey;
use cef::{
    BeforeDownloadCallback, Browser, CefString, DownloadItem, DownloadItemCallback,
    ImplBeforeDownloadCallback, ImplBrowser, ImplDownloadItem, ImplDownloadItemCallback,
};

use super::super::Heard;
use super::super::downloads::{Download, DownloadState, UNFINISHED, Unfinished};
use super::super::mac::tell;
use super::pages::{self, Owner};
use super::run;

/// What a file that is still arriving ends in, so one cut short never passes for a whole one.
const PARTIAL: &str = ".part";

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

fn note_unfinished(folder: &Path, unfinished: &[Unfinished]) {
    let path = folder.join(UNFINISHED);
    let noted = if unfinished.is_empty() {
        std::fs::remove_file(&path)
    } else {
        serde_json::to_vec(unfinished)
            .map_err(io::Error::from)
            .and_then(|bytes| std::fs::write(&path, bytes))
    };
    if let Err(why) = noted
        && why.kind() != io::ErrorKind::NotFound
    {
        eprintln!(
            "attn-app: cannot note downloads in {}: {why}",
            path.display()
        );
    }
}

/// Where a file called `name` arrives: a path that no file has and that no other download was
/// given. Chromium moves a finished download over whatever is at the path it was given.
fn partial(folder: &Path, name: &str, given: impl Fn(&Path) -> bool) -> PathBuf {
    let mut number = 0;
    loop {
        let path = folder.join(match number {
            0 => format!("{name}{PARTIAL}"),
            n => format!("{name} ({n}){PARTIAL}"),
        });
        if path.symlink_metadata().is_err() && !given(&path) {
            return path;
        }
        number += 1;
    }
}

/// Gives a finished file its own name in its folder, or that name with the first free number, as
/// Chrome does. An empty file claims the name first, so no file that is there is ever replaced.
fn finish(partial: &Path, name: &str) -> io::Result<PathBuf> {
    let named = Path::new(name);
    let stem = named.file_stem().unwrap_or_default().to_string_lossy();
    let ending = (named.extension())
        .map(|ending| format!(".{}", ending.to_string_lossy()))
        .unwrap_or_default();
    let mut number = 0;
    let target = loop {
        let target = partial.with_file_name(match number {
            0 => name.to_owned(),
            n => format!("{stem} ({n}){ending}"),
        });
        match File::create_new(&target) {
            Ok(_) => break target,
            Err(why) if why.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(why) => return Err(why),
        }
    };
    if let Err(why) = std::fs::rename(partial, &target) {
        let _ = std::fs::remove_file(&target);
        return Err(why);
    }
    Ok(target)
}

/// Why Chromium stopped a download, by its interrupt reason.
fn interruption(reason: i32) -> String {
    match reason {
        2 => "macOS did not let attn save to Downloads. Allow it in System Settings, Privacy & Security, Files and Folders.",
        3 => "the disk is full.",
        5 => "its name is too long.",
        6 => "it is too large for this disk.",
        7 | 11 | 12 => "macOS or Chromium blocked it as unsafe.",
        1 | 10 | 13 | 14 | 15 => "attn could not write the file.",
        20..=22 => "the connection was lost.",
        23 | 37 => "the site did not answer.",
        33 => "the site has no such file.",
        34 | 36 => "the site did not allow it. You may need to sign in.",
        35 => "the site's certificate is not valid.",
        24 | 30 | 31 | 38 | 39 => "the site stopped sending it.",
        _ => return format!("Chromium stopped it (reason {reason})."),
    }
    .into()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_file_takes_the_first_free_name_and_replaces_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        for (name, taken, want) in [
            ("a.html", vec![], "a.html"),
            ("b.html", vec!["b.html"], "b (1).html"),
            ("c.html", vec!["c.html", "c (1).html"], "c (2).html"),
            ("plain", vec!["plain"], "plain (1)"),
        ] {
            for name in &taken {
                std::fs::write(at(name), "old").unwrap();
            }
            let partial = partial(folder.path(), name, |_| false);
            std::fs::write(&partial, "new").unwrap();
            assert_eq!(finish(&partial, name).unwrap(), at(want));
            assert_eq!(std::fs::read(at(want)).unwrap(), b"new");
            for name in &taken {
                assert_eq!(std::fs::read(at(name)).unwrap(), b"old", "{name}");
            }
            assert!(!partial.exists());
        }
    }

    #[test]
    fn a_file_arrives_where_no_file_is_and_no_other_download_arrives() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        std::fs::write(at("a.html.part"), "old").unwrap();
        let given = at("a.html (1).part");
        let partial = partial(folder.path(), "a.html", |path| path == given);
        assert_eq!(partial, at("a.html (2).part"));
    }
}
