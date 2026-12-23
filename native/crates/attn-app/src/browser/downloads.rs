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
/// The downloads a Chromium profile has not finished, kept in its folder for the next launch.
pub(super) const UNFINISHED: &str = "attn-downloads.json";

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
    Confirming(String),
    Running { received: i64, total: Option<i64> },
    Saved(PathBuf),
    Failed(String),
    Cancelled,
}

impl Download {
    pub(super) fn same(&self, other: &Download) -> bool {
        self.profile == other.profile && self.id == other.id
    }

    fn confirming(&self) -> bool {
        matches!(self.state, DownloadState::Confirming(_))
    }

    fn running(&self) -> bool {
        matches!(self.state, DownloadState::Running { .. })
    }

    fn shelf_rank(&self) -> u8 {
        match self.state {
            DownloadState::Confirming(_) => 0,
            DownloadState::Running { .. } => 1,
            DownloadState::Saved(_) | DownloadState::Failed(_) | DownloadState::Cancelled => 2,
        }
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

/// Notes on this window's clock since when each unconfirmed download stands. Every window has a
/// clock of its own.
pub(super) fn follow_confirming(state: &mut State, now: f64) {
    let shared = state.shared.browser.lock().unwrap();
    let confirming = (shared.downloads.iter())
        .filter(|listed| listed.download.confirming())
        .map(|listed| {
            let download = &listed.download;
            let since = (state.browser.confirming.iter())
                .find(|(profile, id, _)| *profile == download.profile && *id == download.id)
                .map_or(now, |(_, _, since)| *since);
            (download.profile.clone(), download.id, since)
        })
        .collect();
    drop(shared);
    state.browser.confirming = confirming;
}

/// Tells how a download ended when its shelf is out of the person's sight, and clears the shelf
/// of what the person has had time to see.
pub(super) fn keep(state: &mut State, vis: &SurfaceVisibility, tx: &mut Tx) -> bool {
    if state.facts.current_desktop().is_none() {
        return false;
    }
    let now = tx.clock();
    let mut said = None;
    let mut discard = Vec::new();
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
            if download.confirming() {
                if !has_tile {
                    discard.push((download.profile.clone(), download.id));
                    changed = true;
                    return false;
                }
                return true;
            }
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
                match &download.state {
                    DownloadState::Failed(why) => {
                        listed.told = Told::Ended;
                        said = Some((format!("{} did not download: {why}", download.name), false));
                    }
                    DownloadState::Saved(_) => {
                        listed.told = Told::Ended;
                        said = Some((format!("Saved {} to Downloads.", download.name), true));
                    }
                    DownloadState::Confirming(_)
                    | DownloadState::Running { .. }
                    | DownloadState::Cancelled => return has_tile,
                }
            }
            changed |= !has_tile;
            has_tile
        });
        shared.downloads = downloads;
        if changed {
            shared.revision += 1;
        }
    }
    if !discard.is_empty() {
        host::with_host(|host| {
            for (profile, id) in discard {
                host.confirm_download(&profile, id, false);
            }
        });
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
    here.sort_by_key(|download| download.shelf_rank());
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
        DownloadState::Confirming(why) => {
            let (discard_download, save_download) = (download.clone(), download.clone());
            row.wrap().subtitle(why.clone(), t).controls(
                [
                    keyed(
                        "discard",
                        button("Discard").on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            confirm(state, &discard_download, false, tx);
                        }),
                    ),
                    keyed(
                        "save",
                        button("Save").on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            confirm(state, &save_download, true, tx);
                        }),
                    ),
                ],
                Reveal::Always,
            )
        }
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

fn confirm(state: &mut State, download: &Download, save: bool, tx: &mut Tx) {
    let stands = (state.shared.browser.lock().unwrap().downloads.iter())
        .any(|listed| listed.download.same(download) && listed.download.confirming());
    let settled = (state.browser.confirming.iter()).any(|(profile, id, since)| {
        profile == &download.profile
            && *id == download.id
            && tx.clock() >= since + super::permissions::SETTLES_SECONDS
    });
    if !stands || (save && !settled) {
        return;
    }
    host::with_host(|host| host.confirm_download(&download.profile, download.id, save));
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Unfinished {
    pub id: u32,
    pub desktop: String,
    pub tile: String,
    pub name: String,
    pub partial: PathBuf,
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
