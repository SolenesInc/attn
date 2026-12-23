use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use attn_client::TileKey;
use attn_ui::Tokens;
use attn_ui::blocks::Tray;
use attn_ui::system::{Button, IconSize, ListRow, Look, Reveal, Size, Type, icon_button, meter_of};
use rune::{El, Tx};
use serde::{Deserialize, Serialize};

use super::host;
use crate::State;
use crate::settings::machines::bytes_text;
use crate::visibility::SurfaceVisibility;

/// How long a saved file stays on its tile's shelf once the person can see it.
const SAVED_SECONDS: f64 = 15.0;
const SHELF_ROWS: usize = 3;
const METER: f32 = 80.0;
/// What a file that is still arriving ends in, so one cut short never passes for a whole one.
const PARTIAL: &str = ".part";
/// The downloads a Chromium profile has not finished, kept in its folder for the next launch.
const UNFINISHED: &str = "attn-downloads.json";

/// A file a page is saving to the person's Downloads folder. Chromium numbers a profile's
/// downloads across launches.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub profile: String,
    pub id: u32,
    pub tile: TileKey,
    pub name: String,
    pub state: DownloadState,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadState {
    Running { received: i64, total: Option<i64> },
    Saved(PathBuf),
    Failed(String),
    Cancelled,
}

impl Download {
    pub(super) fn same(&self, other: &Download) -> bool {
        self.profile == other.profile && self.id == other.id
    }

    fn running(&self) -> bool {
        matches!(self.state, DownloadState::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Told {
    Nothing,
    GoesOn,
    Ended,
}

pub(crate) struct Listed {
    download: Download,
    told: Told,
    until: Option<f64>,
}

pub(super) fn heard(state: &State, download: Download) {
    let mut shared = state.shared.browser.lock().unwrap();
    let at = (shared.downloads.iter()).position(|listed| listed.download.same(&download));
    match (at, download.state == DownloadState::Cancelled) {
        (Some(at), true) => drop(shared.downloads.remove(at)),
        (None, true) => return,
        (Some(at), false) => shared.downloads[at].download = download,
        (None, false) => shared.downloads.push(Listed {
            download,
            told: Told::Nothing,
            until: None,
        }),
    }
    shared.revision += 1;
    drop(shared);
    wake_peers(state);
}

fn wake_peers(state: &State) {
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|tile| tile.key()));
}

/// Tells how a download ended when its shelf is out of the person's sight, and clears the shelf
/// of what the person has had time to see.
pub(super) fn keep(state: &mut State, vis: &SurfaceVisibility, tx: &mut Tx) -> bool {
    if state.facts.current_desktop().is_none() {
        return false;
    }
    let now = tx.clock();
    let mut said = None;
    let mut changed = false;
    {
        let mut shared = state.shared.browser.lock().unwrap();
        if shared.downloads.is_empty() {
            return false;
        }
        let mut downloads = std::mem::take(&mut shared.downloads);
        let any_shown = vis.shows_tile_kind(&state.facts, super::KIND);
        let shown = |tile: &TileKey| {
            vis.bodies(&state.facts)
                .is_some_and(|(on, leaves)| on.id == tile.desktop && leaves.contains(&tile.tile))
        };
        downloads.retain_mut(|listed| {
            let download = &listed.download;
            if download.profile != state.facts.profiles.selected {
                return true;
            }
            let has_tile = super::has_tile(state, &download.tile);
            let in_view = if super::popped_out(state, &download.tile) {
                (shared.pages.get(&download.tile)).is_some_and(|page| page.shown.is_some())
            } else if has_tile {
                shown(&download.tile)
            } else {
                any_shown
            };
            if download.running() {
                if !has_tile && listed.told == Told::Nothing {
                    listed.told = Told::GoesOn;
                    said = Some((
                        format!(
                            "Still downloading {}. attn says when it ends.",
                            download.name
                        ),
                        true,
                    ));
                }
                return true;
            }
            if in_view {
                listed.told = Told::Ended;
                if matches!(download.state, DownloadState::Saved(_)) {
                    let until = *listed.until.get_or_insert(now + SAVED_SECONDS);
                    if now < until {
                        tx.wake_at(until);
                    }
                    changed |= now >= until;
                    return now < until;
                }
                return true;
            }
            if listed.told != Told::Ended {
                listed.told = Told::Ended;
                said = Some(match &download.state {
                    DownloadState::Failed(why) => {
                        (format!("{} did not download: {why}", download.name), false)
                    }
                    _ => (format!("Saved {} to Downloads.", download.name), true),
                });
            }
            changed |= !has_tile;
            has_tile
        });
        shared.downloads = downloads;
        if changed {
            shared.revision += 1;
        }
    }
    if changed {
        wake_peers(state);
    }
    if let Some((said, went_well)) = said {
        let profile = state.facts.profiles.selected.clone();
        state.window.notify_ended(profile, said, went_well, tx);
        changed = true;
    }
    changed
}

/// The strip under a tile's page with the files the page is saving, and with those of tiles that
/// are gone. Nothing while there are none.
pub(super) fn shelf(state: &State, page: &TileKey, t: &Tokens) -> Option<El> {
    let shared = state.shared.browser.lock().unwrap();
    let mut here: Vec<&Download> = (shared.downloads.iter().rev())
        .map(|listed| &listed.download)
        .filter(|download| {
            download.profile == state.facts.profiles.selected
                && (download.tile == *page || !super::has_tile(state, &download.tile))
        })
        .collect();
    if here.is_empty() {
        return None;
    }
    here.sort_by_key(|download| !download.running());
    let key = format!("tile.{}.downloads.{}", page.tile, page.desktop);
    let more = here.len().saturating_sub(SHELF_ROWS);
    let rows = (here.into_iter().take(SHELF_ROWS)).map(|download| row(&key, download, t));
    let tray = Tray::new(key.clone(), "Downloads").push_all(rows);
    let tray = if more == 0 {
        tray
    } else {
        tray.push(ListRow::note(
            format!("{key}.more"),
            format!("{more} more"),
            Type::Small,
            t.text_muted,
            None,
            t,
        ))
    };
    Some(tray.build(t))
}

fn row(shelf: &str, download: &Download, t: &Tokens) -> El {
    let key = format!("{shelf}.{}", download.id);
    let button = |said: &'static str| {
        Button::new(said)
            .look(Look::Quiet)
            .size(Size::Compact)
            .help(format!("{said}: {}", download.name))
    };
    let keyed = |name: &str, button: Button| El::from(button.build(t)).key(format!("{key}.{name}"));
    let dismiss = || {
        let download = download.clone();
        icon_button(
            format!("{key}.dismiss"),
            format!("Dismiss {}", download.name),
            attn_ui::glyph::TIMES,
            IconSize::Small,
        )
        .size(Size::Small)
        .on_press_tx(move |state: &mut State, _: &mut Tx| forget(state, &download))
        .build(t)
        .into()
    };
    let row = ListRow::new(key.clone(), download.name.clone())
        .still()
        .title(download.name.clone())
        .cut_middle();
    match &download.state {
        DownloadState::Running { received, total } => {
            let (profile, id) = (download.profile.clone(), download.id);
            let said = match total {
                Some(total) => format!("{} of {}", bytes_text(*received), bytes_text(*total)),
                None => bytes_text(*received),
            };
            let row = match total {
                Some(total) => row.aside(meter_of(
                    METER,
                    [
                        (*received as f32, t.accent),
                        ((total - received).max(0) as f32, t.border),
                    ],
                )),
                None => row,
            };
            row.detail(said).controls(
                [keyed(
                    "cancel",
                    button("Cancel").on_press_tx(move |_: &mut State, _: &mut Tx| {
                        host::with_host(|host| host.cancel_download(&profile, id));
                    }),
                )],
                Reveal::Always,
            )
        }
        DownloadState::Saved(path) => {
            let (opened, found) = (path.clone(), path.clone());
            row.detail("Saved to Downloads").controls(
                [
                    keyed(
                        "open",
                        button("Open").on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            on_file(state, &opened, |host, path| host.open_file(path), tx);
                        }),
                    ),
                    keyed(
                        "show",
                        button("Show in Finder").on_press_tx(
                            move |state: &mut State, tx: &mut Tx| {
                                on_file(state, &found, |host, path| host.show_file(path), tx);
                            },
                        ),
                    ),
                    dismiss(),
                ],
                Reveal::Always,
            )
        }
        DownloadState::Failed(why) => row
            .wrap()
            .subtitle(format!("Did not download: {why}"), t)
            .controls([dismiss()], Reveal::Always),
        DownloadState::Cancelled => row,
    }
    .build(t)
}

fn forget(state: &State, download: &Download) {
    let mut shared = state.shared.browser.lock().unwrap();
    (shared.downloads).retain(|listed| !listed.download.same(download));
    shared.revision += 1;
    drop(shared);
    wake_peers(state);
}

fn on_file(
    state: &mut State,
    path: &Path,
    act: impl FnOnce(&mut dyn super::BrowserHost, &Path) -> bool,
    tx: &mut Tx,
) {
    let mut done = false;
    host::with_host(|host| done = act(host, path));
    if !done {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let said = format!("{name} could not be opened. It may no longer be in Downloads.");
        state.window.notify(said, tx);
    }
}

/// Where a file called `name` arrives: a path that no file has and that no other download was
/// given. Chromium moves a finished download over whatever is at the path it was given.
pub(super) fn partial(folder: &Path, name: &str, given: impl Fn(&Path) -> bool) -> PathBuf {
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
pub(super) fn finish(partial: &Path, name: &str) -> io::Result<PathBuf> {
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
pub(super) fn interruption(reason: i32) -> String {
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Unfinished {
    pub id: u32,
    pub desktop: String,
    pub tile: String,
    pub name: String,
    pub partial: PathBuf,
}

pub(super) fn note_unfinished(folder: &Path, unfinished: &[Unfinished]) {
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

/// The downloads the last run of attn ended before they did, in every profile under `root`,
/// without what they left on the disk.
pub(super) fn take_unfinished(root: &Path) -> Vec<Download> {
    let Ok(profiles) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut cut_short = Vec::new();
    for entry in profiles.flatten() {
        let path = entry.path().join(UNFINISHED);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let _ = std::fs::remove_file(&path);
        let left: Vec<Unfinished> = serde_json::from_slice(&bytes).unwrap_or_default();
        cut_short.extend(left.into_iter().map(|left| {
            let _ = std::fs::remove_file(&left.partial);
            Download {
                profile: entry.file_name().to_string_lossy().into_owned(),
                id: left.id,
                tile: TileKey {
                    desktop: left.desktop,
                    tile: left.tile,
                },
                name: left.name,
                state: DownloadState::Failed("attn quit before it ended.".into()),
            }
        }));
    }
    cut_short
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
