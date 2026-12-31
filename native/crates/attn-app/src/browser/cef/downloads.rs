use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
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
/// Blink's `kActivationLifespan` (`third_party/blink/public/common/frame/user_activation_state.h`).
const GESTURE_WINDOW_SECONDS: f64 = 5.0;
const MAX_BROWSE_ENTRIES: usize = 8;

/// A download by its browser and Chromium's number for it.
type Key = (i32, u32);

struct Running {
    profile: String,
    folder: PathBuf,
    tile: TileKey,
    name: String,
    partial: PathBuf,
    callback: Option<DownloadItemCallback>,
    cancelled: bool,
}

struct Pending {
    profile: String,
    folder: PathBuf,
    tile: TileKey,
    name: String,
    received: i64,
    total: Option<i64>,
    callback: BeforeDownloadCallback,
    item_callback: Option<DownloadItemCallback>,
}

#[derive(Default)]
struct BrowserGesture {
    last_input: Option<f64>,
    popup_navigation: bool,
    browses: VecDeque<(String, bool)>,
}

#[derive(Default)]
struct Gestures {
    browsers: HashMap<i32, BrowserGesture>,
    person_navigations: HashMap<TileKey, String>,
}

impl Gestures {
    fn note_input(&mut self, browser: i32, now: f64) {
        self.browsers.entry(browser).or_default().last_input = Some(now);
    }

    fn note_popup_navigation(&mut self, browser: i32) {
        self.browsers.entry(browser).or_default().popup_navigation = true;
    }

    fn note_person_navigation(&mut self, tile: &TileKey, url: &str) {
        self.person_navigations
            .insert(tile.clone(), normalize_url(url).to_owned());
    }

    fn take_person_navigation(
        &mut self,
        tile: Option<&TileKey>,
        url: &str,
        clear_mismatch: bool,
    ) -> bool {
        let Some(tile) = tile else {
            return false;
        };
        let normalized = normalize_url(url);
        let matched = self
            .person_navigations
            .get(tile)
            .is_some_and(|expected| expected == normalized);
        if matched || clear_mismatch {
            self.person_navigations.remove(tile);
        }
        matched
    }

    fn note_browse(
        &mut self,
        tile: Option<&TileKey>,
        browser: i32,
        main: bool,
        url: String,
        user_gesture: bool,
        is_redirect: bool,
    ) {
        if is_redirect {
            return;
        }
        let by_person = self.take_person_navigation(tile, &url, main);
        let entry = self.browsers.entry(browser).or_default();
        let gesture = user_gesture || by_person || std::mem::take(&mut entry.popup_navigation);
        if entry.browses.len() >= MAX_BROWSE_ENTRIES {
            entry.browses.pop_front();
        }
        entry
            .browses
            .push_back((normalize_url(&url).to_owned(), gesture));
    }

    fn navigated(&mut self, browser: i32) {
        if let Some(entry) = self.browsers.get_mut(&browser) {
            entry.last_input = None;
            entry.popup_navigation = false;
            entry.browses.clear();
        }
    }

    fn forget(&mut self, browser: i32) {
        self.browsers.remove(&browser);
    }

    fn has_gesture(
        &mut self,
        tile: Option<&TileKey>,
        browser: i32,
        original_url: &str,
        url: &str,
        now: f64,
    ) -> bool {
        let orig = normalize_url(original_url);
        let final_url = normalize_url(url);
        let by_person = self.take_person_navigation(tile, orig, false)
            || self.take_person_navigation(tile, final_url, false);
        let Some(entry) = self.browsers.get_mut(&browser) else {
            return by_person;
        };
        if let Some(pos) = entry
            .browses
            .iter()
            .rposition(|(u, _)| u == orig || u == final_url)
        {
            return by_person
                || entry
                    .browses
                    .remove(pos)
                    .is_some_and(|(_, gesture)| gesture);
        }
        if by_person || std::mem::take(&mut entry.popup_navigation) {
            return true;
        }
        entry.last_input.is_some_and(|at| {
            let elapsed = now - at;
            (0.0..=GESTURE_WINDOW_SECONDS).contains(&elapsed)
        })
    }
}

thread_local! {
    static RUNNING: RefCell<HashMap<Key, Running>> = RefCell::new(HashMap::new());
    static PENDING: RefCell<HashMap<Key, Pending>> = RefCell::new(HashMap::new());
    static GESTURES: RefCell<Gestures> = RefCell::new(Gestures::default());
}

fn busy_id(id: i32) -> bool {
    RUNNING.with_borrow(|running| running.keys().any(|(browser, _)| *browser == id))
        || PENDING.with_borrow(|pending| pending.keys().any(|(browser, _)| *browser == id))
}

/// Whether a browser still downloads or waits for confirmation: Chromium cancels its downloads as
/// it closes.
pub(super) fn busy(browser: &Browser) -> bool {
    busy_id(browser.identifier())
}

pub(super) fn note_input(browser: &Browser) {
    note_input_id(browser.identifier());
}

pub(super) fn note_input_id(browser: i32) {
    let now = run::now();
    GESTURES.with_borrow_mut(|gestures| gestures.note_input(browser, now));
}

pub(super) fn note_popup_navigation(browser: &Browser) {
    let id = browser.identifier();
    GESTURES.with_borrow_mut(|gestures| gestures.note_popup_navigation(id));
}

pub(super) fn note_person_navigation(tile: &TileKey, url: &str) {
    GESTURES.with_borrow_mut(|gestures| gestures.note_person_navigation(tile, url));
}

pub(super) fn note_browse(
    tile: Option<&TileKey>,
    browser: &Browser,
    main: bool,
    url: String,
    user_gesture: bool,
    is_redirect: bool,
) {
    let id = browser.identifier();
    GESTURES.with_borrow_mut(|gestures| {
        gestures.note_browse(tile, id, main, url, user_gesture, is_redirect);
    });
}

pub(super) fn navigated(browser: &Browser) {
    let id = browser.identifier();
    GESTURES.with_borrow_mut(|gestures| gestures.navigated(id));
    discard_browser(browser);
}

pub(super) fn forget_browser(browser: &Browser) {
    let id = browser.identifier();
    GESTURES.with_borrow_mut(|gestures| gestures.forget(id));
}

fn close_if_idle(browser_id: i32) {
    if !busy_id(browser_id) {
        run::after(0.0, move || pages::close_left(browser_id));
    }
}

fn discard_matching(matches: impl Fn(i32, &Pending) -> bool) {
    let gone: Vec<(Key, Pending)> = PENDING.with_borrow_mut(|all| {
        let keys: Vec<Key> = (all.iter())
            .filter(|((browser, _), pending)| matches(*browser, pending))
            .map(|(key, _)| *key)
            .collect();
        keys.into_iter()
            .filter_map(|key| all.remove(&key).map(|pending| (key, pending)))
            .collect()
    });
    for ((browser_id, id), pending) in gone {
        if let Some(callback) = pending.item_callback {
            callback.cancel();
        }
        drop(pending.callback);
        tell(Heard::Download(Download {
            profile: pending.profile,
            id,
            tile: pending.tile,
            name: pending.name,
            state: DownloadState::Cancelled,
        }));
        close_if_idle(browser_id);
    }
}

/// Discards unconfirmed downloads owned by `browser`. Default is no.
pub(super) fn discard_browser(browser: &Browser) {
    let id = browser.identifier();
    discard_matching(|browser_id, _| browser_id == id);
}

/// Starts a download in the person's Downloads folder, or holds it for confirmation when the file
/// is dangerous or started without a user gesture. Blocks HTTP downloads from HTTPS pages and
/// HTTPS redirects to HTTP.
/// Chromium asks again, with the same number, when it starts one over that broke.
pub(super) fn begin(
    owner: Owner,
    browser: &Browser,
    item: &DownloadItem,
    suggested: &str,
    callback: &BeforeDownloadCallback,
) {
    let key = (browser.identifier(), item.id());
    let url = CefString::from(&item.url()).to_string();
    let original_url = CefString::from(&item.original_url()).to_string();
    let page_url = owner.page_url(browser);
    let name = sanitize_name(suggested);
    if let Some(why) = mixed_content_reason(page_url.as_deref(), &url, &original_url) {
        if let Some((profile, _, tile)) = owner.tile() {
            tell(Heard::Download(Download {
                profile,
                id: key.1,
                tile,
                name,
                state: DownloadState::Failed(why.into()),
            }));
        }
        owner.became_download(browser);
        return;
    }
    let again = RUNNING.with_borrow(|running| Some(running.get(&key)?.partial.clone()));
    if let Some(partial) = again {
        return go_on(callback, &partial);
    }
    let (Some((profile, folder, tile)), Some(home)) = (owner.tile(), std::env::home_dir()) else {
        return;
    };
    let mime = CefString::from(&item.mime_type()).to_string();
    let dangerous = is_dangerous_download(&name, &mime);
    let now = run::now();
    let user_gesture = GESTURES.with_borrow_mut(|gestures| {
        gestures.has_gesture(Some(&tile), key.0, &original_url, &url, now)
    });
    if let Some(why) = confirm_reason(dangerous, user_gesture) {
        let received = item.received_bytes();
        let total = Some(item.total_bytes()).filter(|total| *total > 0);
        tell(Heard::Download(Download {
            profile: profile.clone(),
            id: key.1,
            tile: tile.clone(),
            name: name.clone(),
            state: DownloadState::Confirming(why.into()),
        }));
        let pending = Pending {
            profile,
            folder,
            tile,
            name,
            received,
            total,
            callback: callback.clone(),
            item_callback: None,
        };
        PENDING.with_borrow_mut(|all| all.insert(key, pending));
        owner.became_download(browser);
        return;
    }
    start_running(
        key,
        Starting {
            profile,
            folder,
            tile,
            name,
            state: progress(item),
            item_callback: None,
        },
        &home,
        callback,
    );
    owner.became_download(browser);
}

struct Starting {
    profile: String,
    folder: PathBuf,
    tile: TileKey,
    name: String,
    state: DownloadState,
    item_callback: Option<DownloadItemCallback>,
}

fn start_running(key: Key, starting: Starting, home: &Path, callback: &BeforeDownloadCallback) {
    let partial = RUNNING.with_borrow(|all| {
        partial(&home.join("Downloads"), &starting.name, |path| {
            all.values().any(|running| running.partial == path)
        })
    });
    let running = Running {
        profile: starting.profile,
        folder: starting.folder,
        tile: starting.tile,
        name: starting.name,
        partial: partial.clone(),
        callback: starting.item_callback,
        cancelled: false,
    };
    tell(Heard::Download(running.download(key.1, starting.state)));
    let folder = running.folder.clone();
    RUNNING.with_borrow_mut(|all| all.insert(key, running));
    note(&folder);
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
    let pending_done = PENDING.with_borrow_mut(|all| {
        let pending = all.get_mut(&key)?;
        pending.item_callback = callback.cloned();
        pending.received = item.received_bytes();
        pending.total = Some(item.total_bytes()).filter(|total| *total > 0);
        Some(item.is_in_progress() != 1)
    });
    if let Some(done) = pending_done {
        if done && let Some(pending) = PENDING.with_borrow_mut(|all| all.remove(&key)) {
            drop(pending.callback);
            tell(Heard::Download(Download {
                profile: pending.profile,
                id: key.1,
                tile: pending.tile,
                name: pending.name,
                state: DownloadState::Cancelled,
            }));
            close_if_idle(key.0);
        }
        return;
    }
    let at = CefString::from(&item.full_path()).to_string();
    let mut late = None;
    let moved = RUNNING.with_borrow_mut(|all| {
        let running = all.get_mut(&key)?;
        running.callback = callback.cloned();
        if running.cancelled
            && item.is_in_progress() == 1
            && let Some(callback) = callback
        {
            late = Some(callback.clone());
        }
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
    if let Some(callback) = late {
        return callback.cancel();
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
    close_if_idle(key.0);
}

pub(super) fn confirm(profile: &str, id: u32, save: bool) {
    let found = PENDING.with_borrow_mut(|all| {
        let key = *(all.iter())
            .find(|((_, number), pending)| *number == id && pending.profile == profile)?
            .0;
        all.remove(&key).map(|pending| (key, pending))
    });
    let Some((key, pending)) = found else {
        return;
    };
    if save && let Some(home) = std::env::home_dir() {
        start_running(
            key,
            Starting {
                profile: pending.profile,
                folder: pending.folder,
                tile: pending.tile,
                name: pending.name,
                state: DownloadState::Running {
                    received: pending.received,
                    total: pending.total,
                },
                item_callback: pending.item_callback,
            },
            &home,
            &pending.callback,
        );
        return;
    }
    if let Some(callback) = pending.item_callback {
        callback.cancel();
    }
    drop(pending.callback);
    tell(Heard::Download(Download {
        profile: pending.profile,
        id: key.1,
        tile: pending.tile,
        name: pending.name,
        state: DownloadState::Cancelled,
    }));
    close_if_idle(key.0);
}

pub(super) fn cancel(profile: &str, id: u32) {
    cancel_matching(|number, running| number == id && running.profile == profile);
}

/// A download that has not told of its progress yet has no callback, and is cancelled as it does.
fn cancel_matching(matches: impl Fn(u32, &Running) -> bool) {
    let callbacks: Vec<DownloadItemCallback> = RUNNING.with_borrow_mut(|all| {
        (all.iter_mut())
            .filter(|((_, id), running)| matches(*id, running))
            .filter_map(|(_, running)| {
                running.cancelled = true;
                running.callback.clone()
            })
            .collect()
    });
    for callback in callbacks {
        callback.cancel();
    }
}

/// Stops the profile's downloads for good, so that the browsers they keep can close.
pub(super) fn stop(profile: &str) {
    discard_matching(|_, pending| pending.profile == profile);
    cancel_matching(|_, running| running.profile == profile);
}

/// Stops every download as attn quits. Unconfirmed ones are discarded; confirmed ones keep their
/// notes for the next launch to tell.
pub(super) fn stop_all() {
    for pending in PENDING.take().into_values() {
        if let Some(callback) = pending.item_callback {
            callback.cancel();
        }
        drop(pending.callback);
    }
    for running in RUNNING.take().into_values() {
        if let Some(callback) = running.callback {
            callback.cancel();
        }
    }
    GESTURES.take();
}

fn normalize_url(url: &str) -> &str {
    url.split('#').next().unwrap_or(url).trim_end_matches('/')
}

fn has_scheme(url: &str, scheme: &str) -> bool {
    url.get(..scheme.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
}

fn mixed_content_reason(
    page_url: Option<&str>,
    url: &str,
    original_url: &str,
) -> Option<&'static str> {
    if page_url.is_some_and(|page| has_scheme(page, "https://"))
        && (has_scheme(url, "http://") || has_scheme(original_url, "http://"))
    {
        return Some("an HTTPS page cannot download over HTTP.");
    }
    if has_scheme(original_url, "https://") && has_scheme(url, "http://") {
        return Some("an HTTPS download cannot redirect over HTTP.");
    }
    None
}

fn sanitize_name(suggested: &str) -> String {
    let base = Path::new(suggested)
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let clean = base.trim_start_matches('.');
    if clean.is_empty() {
        "download".into()
    } else {
        clean.into()
    }
}

/// Extensions Chromium flags on macOS (`PLATFORM_TYPE_MAC` in
/// `components/safe_browsing/content/resources/download_file_types/download_file_types.asciipb`
/// version 70) plus macOS launcher, shell, and disk-image types (`app`, `iso`, `terminal`,
/// `tool`, `zsh`).
fn is_dangerous_extension(ext: &str) -> bool {
    matches!(
        ext,
        "action"
            | "app"
            | "applescript"
            | "as"
            | "atloc"
            | "bash"
            | "caction"
            | "cdr"
            | "class"
            | "command"
            | "configprofile"
            | "cpgz"
            | "crx"
            | "csh"
            | "dart"
            | "dc42"
            | "definition"
            | "diskcopy42"
            | "dmg"
            | "dmgpart"
            | "dvdr"
            | "dylib"
            | "efi"
            | "fileloc"
            | "ftploc"
            | "img"
            | "imgpart"
            | "inetloc"
            | "internetconnect"
            | "iso"
            | "jar"
            | "jnlp"
            | "ksh"
            | "mobileconfig"
            | "mpkg"
            | "ndif"
            | "networkconnect"
            | "osas"
            | "osax"
            | "oxt"
            | "pax"
            | "pkg"
            | "pl"
            | "py"
            | "pyc"
            | "pyd"
            | "pyo"
            | "pyw"
            | "pyz"
            | "pyzw"
            | "rb"
            | "scpt"
            | "scptd"
            | "seplugin"
            | "service"
            | "sh"
            | "shar"
            | "smi"
            | "sparsebundle"
            | "sparseimage"
            | "spl"
            | "swf"
            | "tcsh"
            | "terminal"
            | "toast"
            | "tool"
            | "udif"
            | "webloc"
            | "wflow"
            | "workflow"
            | "xip"
            | "zsh"
    )
}

fn is_dangerous_mime(essence: &str) -> bool {
    matches!(
        essence,
        "application/java-archive"
            | "application/vnd.apple.installer+xml"
            | "application/x-apple-aspen-config"
            | "application/x-apple-diskimage"
            | "application/x-csh"
            | "application/x-executable"
            | "application/x-java-jnlp-file"
            | "application/x-mach-binary"
            | "application/x-sh"
            | "application/x-shellscript"
            | "text/x-shellscript"
    )
}

fn is_dangerous_download(name: &str, mime: &str) -> bool {
    let trimmed = name.trim_end_matches(|c: char| c.is_ascii_whitespace() || c == '.');
    let bad_ext = Path::new(trimmed)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| is_dangerous_extension(&ext.to_ascii_lowercase()));
    if bad_ext {
        return true;
    }
    let essence = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    is_dangerous_mime(&essence)
}

fn confirm_reason(dangerous: bool, user_gesture: bool) -> Option<&'static str> {
    match (dangerous, user_gesture) {
        (true, false) => Some("Offered without a click; this file type can run on your Mac."),
        (true, true) => Some("This file type can run on your Mac."),
        (false, false) => Some("Offered by the page without a click."),
        (false, true) => None,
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

    #[test]
    fn dangerous_download_classifies_mac_executables_launchers_and_mimes() {
        for (name, mime, want) in [
            ("App.dmg", "application/octet-stream", true),
            ("setup.PKG", "application/octet-stream", true),
            ("run.command", "text/plain", true),
            ("install.sh", "text/plain", true),
            ("shell.zsh", "text/plain", true),
            ("launch.terminal", "application/octet-stream", true),
            ("vpn.mobileconfig", "application/octet-stream", true),
            ("link.webloc", "application/octet-stream", true),
            ("link.inetloc", "application/octet-stream", true),
            ("script.scpt", "application/octet-stream", true),
            ("tool.jar", "application/octet-stream", true),
            ("disc.iso", "application/octet-stream", true),
            ("bundle.app", "application/octet-stream", true),
            ("invoice.pdf.command", "application/pdf", true),
            ("trailing.dmg. ", "application/octet-stream", true),
            ("installer", "application/x-apple-diskimage", true),
            ("runner", "application/x-sh; charset=utf-8", true),
            ("binary", "application/x-mach-binary", true),
            ("report.html", "text/html", false),
            ("statement.pdf", "application/pdf", false),
            ("archive.zip", "application/zip", false),
            ("photo.png", "image/png", false),
            ("data.csv", "text/csv", false),
            ("plain", "text/plain", false),
        ] {
            assert_eq!(is_dangerous_download(name, mime), want, "{name} ({mime})");
        }
    }

    #[test]
    fn mixed_content_blocks_http_downloads_from_https_pages_and_downgrade_redirects() {
        for (page, url, original, want) in [
            (
                Some("https://site.example/files"),
                "http://cdn.example/a.zip",
                "http://cdn.example/a.zip",
                true,
            ),
            (
                Some("https://site.example/files"),
                "http://cdn.example/a.zip",
                "https://site.example/dl",
                true,
            ),
            (
                Some("https://site.example/files"),
                "https://cdn.example/a.zip",
                "http://site.example/dl",
                true,
            ),
            (
                Some("HTTPS://site.example/files"),
                "HTTP://cdn.example/a.zip",
                "HTTP://cdn.example/a.zip",
                true,
            ),
            (
                None,
                "http://cdn.example/a.zip",
                "https://site.example/dl",
                true,
            ),
            (
                None,
                "HTTP://cdn.example/a.zip",
                "HTTPS://site.example/dl",
                true,
            ),
            (
                Some("http://site.example/files"),
                "http://cdn.example/a.zip",
                "https://other.example/dl",
                true,
            ),
            (
                Some("https://site.example/files"),
                "https://cdn.example/a.zip",
                "https://site.example/dl",
                false,
            ),
            (
                Some("https://site.example/files"),
                "blob:https://site.example/123",
                "blob:https://site.example/123",
                false,
            ),
            (
                Some("http://127.0.0.1:8080/files"),
                "http://127.0.0.1:8080/file",
                "http://127.0.0.1:8080/file",
                false,
            ),
            (
                None,
                "http://example.com/a.zip",
                "http://example.com/a.zip",
                false,
            ),
            (
                None,
                "https://cdn.example/a.zip",
                "http://site.example/dl",
                false,
            ),
        ] {
            assert_eq!(
                mixed_content_reason(page, url, original).is_some(),
                want,
                "{page:?} -> {original} -> {url}"
            );
        }
    }

    #[test]
    fn sanitize_name_strips_paths_and_leading_dots() {
        for (raw, want) in [
            ("../evil.sh", "evil.sh"),
            ("/etc/passwd", "passwd"),
            (".zshrc", "zshrc"),
            ("..hidden", "hidden"),
            ("...", "download"),
            ("", "download"),
            ("report.pdf", "report.pdf"),
        ] {
            assert_eq!(sanitize_name(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn gesture_tracker_requires_activation_on_the_current_document() {
        let tile = TileKey {
            desktop: "work/desktop_1".into(),
            tile: "browser".into(),
        };
        let mut g = Gestures::default();
        assert!(!g.has_gesture(Some(&tile), 1, "https://a/f.pdf", "https://a/f.pdf", 10.0));

        g.note_input(1, 10.0);
        assert!(g.has_gesture(Some(&tile), 1, "blob:https://a/1", "blob:https://a/1", 14.9));
        assert!(!g.has_gesture(Some(&tile), 1, "blob:https://a/1", "blob:https://a/1", 15.1));
        assert!(!g.has_gesture(Some(&tile), 1, "blob:https://a/1", "blob:https://a/1", 9.0));

        g.note_input(1, 20.0);
        g.note_browse(
            Some(&tile),
            1,
            true,
            "https://evil/driveby.pdf".into(),
            false,
            false,
        );
        assert!(
            !g.has_gesture(
                Some(&tile),
                1,
                "https://evil/driveby.pdf",
                "https://evil/driveby.pdf",
                20.5
            ),
            "non-gesture navigation must not inherit a recent click"
        );

        g.note_input(1, 20.0);
        g.navigated(1);
        assert!(
            !g.has_gesture(
                Some(&tile),
                1,
                "blob:https://evil/1",
                "blob:https://evil/1",
                20.1
            ),
            "navigating to a new page clears prior document input"
        );

        g.note_browse(
            Some(&tile),
            1,
            true,
            "https://good/dl#top".into(),
            true,
            false,
        );
        g.note_browse(
            Some(&tile),
            1,
            true,
            "https://cdn/file.pdf".into(),
            false,
            true,
        );
        assert!(
            g.has_gesture(
                Some(&tile),
                1,
                "https://good/dl",
                "https://cdn/file.pdf",
                50.0
            ),
            "clicked navigation survives redirect and slow server response"
        );

        g.note_person_navigation(&tile, "https://good/direct.pdf");
        g.note_browse(
            Some(&tile),
            2,
            true,
            "https://good/direct.pdf/".into(),
            false,
            false,
        );
        assert!(g.has_gesture(
            Some(&tile),
            2,
            "https://good/direct.pdf/",
            "https://good/direct.pdf/",
            60.0
        ));
        assert!(
            !g.has_gesture(
                Some(&tile),
                2,
                "blob:https://evil/later",
                "blob:https://evil/later",
                60.1
            ),
            "person navigation gesture is consumed once and cannot authorize a later drive-by"
        );

        g.note_person_navigation(&tile, "https://good/one.pdf");
        g.note_browse(
            Some(&tile),
            2,
            true,
            "https://agent/other.pdf".into(),
            false,
            false,
        );
        assert!(
            !g.has_gesture(
                Some(&tile),
                2,
                "https://agent/other.pdf",
                "https://agent/other.pdf",
                61.0
            ),
            "agent navigation to another URL does not consume a person navigation gesture"
        );

        g.note_popup_navigation(3);
        g.note_browse(
            Some(&tile),
            3,
            true,
            "https://good/popup.pdf".into(),
            false,
            false,
        );
        assert!(g.has_gesture(
            Some(&tile),
            3,
            "https://good/popup.pdf",
            "https://good/popup.pdf",
            70.0
        ));
        assert!(!g.has_gesture(
            Some(&tile),
            3,
            "blob:https://evil/popup-later",
            "blob:https://evil/popup-later",
            70.1
        ));
    }
}
