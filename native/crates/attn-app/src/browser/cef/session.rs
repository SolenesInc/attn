use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use attn_client::TileKey;
use cef::Browser;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::super::mac::CONTROL_WORLD;
use super::super::{Tab, kept};
use super::agent::{self, Tools};
use super::run;

/// Where a restored tab starts, so its page has a renderer to take the script that gives it back
/// what it kept: a tab made with no address had none, and never answered.
pub(super) const BLANK: &str = "about:blank";

/// The longest a quit, or a closing page's browsers, wait for the session storage to be read.
/// Each page answered in 1 ms in Chrome 159; a page whose script hangs never answers.
const LONGEST_READ_SECONDS: f64 = 0.5;

const READ: &str = "(() => {
    const items = [];
    for (let i = 0; i < sessionStorage.length; i++) {
        const key = sessionStorage.key(i);
        items.push([key, sessionStorage.getItem(key)]);
    }
    return { origin: location.origin, items };
})()";

/// A tab's session storage, as its page's close or a quit leaves it for the tab's next page: the
/// items its main frame's origin held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Kept {
    #[serde(default)]
    pub tab: String,
    pub origin: String,
    pub items: Vec<(String, String)>,
}

/// A tile's tabs as its page's close or a quit finds them: what they kept and have not given back
/// yet, and the live tabs to read.
pub(super) struct Keeping {
    pub folder: PathBuf,
    pub tile: TileKey,
    pub kept: Vec<Kept>,
    pub live: Vec<(String, Tools, Browser)>,
}

impl Keeping {
    /// Keeps what a live tab's page holds now in place of what the tab had not given back.
    fn hold(&mut self, now: Kept) {
        self.kept.retain(|kept| kept.tab != now.tab);
        self.kept.push(now);
    }
}

type Waiting = Vec<Box<dyn FnOnce()>>;

thread_local! {
    /// The tiles whose closed page is still handing over its session storage, each with what waits
    /// for that.
    static LEAVING: RefCell<HashMap<TileKey, Waiting>> = RefCell::new(HashMap::new());
}

/// Takes what a tile's tabs kept out of its Chromium profile's folder: the page that takes it
/// holds it from then on, and keeps it again as it closes.
pub(super) fn take(folder: &Path, tile: &TileKey) -> Vec<Kept> {
    let path = kept::file(folder, tile);
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    if let Err(why) = std::fs::remove_file(&path) {
        eprintln!("attn-app: cannot remove {}: {why}", path.display());
    }
    serde_json::from_slice(&bytes).unwrap_or_else(|why| {
        eprintln!(
            "attn-app: {} holds no session storage: {why}",
            path.display()
        );
        Vec::new()
    })
}

/// Leaves what a tile's tabs keep in its Chromium profile's folder for the tile's next page.
pub(super) fn keep(folder: &Path, tile: &TileKey, kept: &[Kept]) {
    let path = kept::file(folder, tile);
    if kept.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let written = serde_json::to_vec(kept)
        .map_err(|why| why.to_string())
        .and_then(|bytes| {
            std::fs::create_dir_all(folder.join(kept::FOLDER))
                .and_then(|()| std::fs::write(&path, bytes))
                .map_err(|why| why.to_string())
        });
    if let Err(why) = written {
        eprintln!(
            "attn-app: cannot keep session storage in {}: {why}",
            path.display()
        );
    }
}

/// What each of a tile's tabs kept: by tab id, or, for a tile of one tab, whose id is new each
/// time its page opens, what its one tab kept.
pub(super) fn of_tabs(tabs: &[Tab], kept: Vec<Kept>) -> Vec<Option<Kept>> {
    if tabs.len() == 1 && kept.len() == 1 {
        return kept.into_iter().map(Some).collect();
    }
    (tabs.iter())
        .map(|tab| kept.iter().find(|kept| kept.tab == tab.id).cloned())
        .collect()
}

fn read(tools: &Tools, browser: &Browser, tab: String, done: impl FnOnce(Option<Kept>) + 'static) {
    agent::in_world(tools, browser, READ.into(), move |read| {
        let read =
            read.and_then(|read| serde_json::from_value::<Kept>(read).map_err(|e| e.to_string()));
        done(match read {
            Ok(kept) if kept.origin != "null" && !kept.items.is_empty() => {
                Some(Kept { tab, ..kept })
            }
            _ => None,
        })
    });
}

/// The keeping of some tiles' session storage, written once every live tab has answered or
/// `LONGEST_READ_SECONDS` have passed. A tab that never answers holds on to it, so finishing takes
/// everything out.
struct Reading {
    tiles: RefCell<Vec<Keeping>>,
    left: Cell<usize>,
    then: Cell<Option<Box<dyn FnOnce()>>>,
}

impl Reading {
    fn finish(self: &Rc<Self>) {
        let Some(then) = self.then.take() else {
            return;
        };
        let tiles = self.tiles.take();
        run::after(0.0, move || {
            for tile in &tiles {
                keep(&tile.folder, &tile.tile, &tile.kept);
            }
            then();
        });
    }
}

/// Reads the live tabs' session storage and leaves each tile's in its profile's folder, then
/// runs `then` from the run loop.
pub(super) fn keep_all(mut tiles: Vec<Keeping>, then: Box<dyn FnOnce()>) {
    let reads: Vec<(usize, String, Tools, Browser)> = (tiles.iter_mut().enumerate())
        .flat_map(|(at, tile)| {
            (tile.live.drain(..)).map(move |(tab, tools, browser)| (at, tab, tools, browser))
        })
        .collect();
    let reading = Rc::new(Reading {
        tiles: RefCell::new(tiles),
        left: Cell::new(reads.len()),
        then: Cell::new(Some(then)),
    });
    if reads.is_empty() {
        return reading.finish();
    }
    let late = reading.clone();
    run::after(LONGEST_READ_SECONDS, move || late.finish());
    for (at, tab, tools, browser) in reads {
        let reading = reading.clone();
        read(&tools, &browser, tab, move |kept| {
            if let (Some(tile), Some(kept)) = (reading.tiles.borrow_mut().get_mut(at), kept) {
                tile.hold(kept);
            }
            reading.left.set(reading.left.get() - 1);
            if reading.left.get() == 0 {
                reading.finish();
            }
        });
    }
}

/// Keeps what a closing page's tabs hold for the tile's next page, then runs `then`, and after it
/// what waits by [`once_left`].
pub(super) fn leave(page: Keeping, then: impl FnOnce() + 'static) {
    let tile = page.tile.clone();
    LEAVING.with_borrow_mut(|leaving| leaving.insert(tile.clone(), Vec::new()));
    let left = move || {
        then();
        let waiting = LEAVING.with_borrow_mut(|leaving| leaving.remove(&tile));
        for f in waiting.unwrap_or_default() {
            f();
        }
    };
    keep_all(vec![page], Box::new(left));
}

/// Whether a closed page of the tile is still handing over its session storage, so the tile's next
/// page has none of it yet.
pub(super) fn leaving(tile: &TileKey) -> bool {
    LEAVING.with_borrow(|leaving| leaving.contains_key(tile))
}

/// Runs `f` once no closed page of the tile is handing over its session storage: at once when none
/// is.
pub(super) fn once_left(tile: &TileKey, f: impl FnOnce() + 'static) {
    let now = LEAVING.with_borrow_mut(|leaving| match leaving.get_mut(tile) {
        Some(waiting) => {
            waiting.push(Box::new(f));
            None
        }
        None => Some(f),
    });
    if let Some(f) = now {
        f();
    }
}

/// [`once_left`] for every tile.
pub(super) fn once_all_left(f: Box<dyn FnOnce()>) {
    match LEAVING.with_borrow(|leaving| leaving.keys().next().cloned()) {
        Some(tile) => once_left(&tile, move || once_all_left(f)),
        None => f(),
    }
}

/// Gives a tab made blank what it kept before its page's own scripts run, by a script on each
/// new document of the kept origin, then runs `load`. Chromium runs such a script only while the
/// page's events are on: in Chrome 159, with them off, the page read nothing.
pub(super) fn restore(
    tools: &Tools,
    browser: &Browser,
    kept: &Kept,
    load: impl FnOnce() + 'static,
) {
    let source = format!(
        "(() => {{
            if (window !== window.top || location.origin !== {origin} || sessionStorage.length) return;
            for (const [key, value] of {items}) sessionStorage.setItem(key, value);
        }})()",
        origin = json!(kept.origin),
        items = json!(kept.items),
    );
    say_failed(tools, browser, "Page.enable", json!({}));
    let params = json!({"source": source, "worldName": CONTROL_WORLD});
    tools.call(
        browser,
        "Page.addScriptToEvaluateOnNewDocument",
        params,
        move |added| {
            if let Err(why) = added {
                eprintln!("attn-app: Chromium restores no session storage: {why}");
            }
            load();
        },
    );
}

/// As a restored tab's page commits: runs the script that gives it back what it kept, which
/// Chromium otherwise runs only with the page's own first script, and, after the blank start,
/// drops that start from the tab's history. Chromium drops it before this returns, so
/// `start_dropped` runs inside the call. When the page is of `origin`, it has its storage back:
/// `given` runs, and the page's events go off, which ends the script.
pub(super) fn arrived(
    tools: &Tools,
    browser: &Browser,
    origin: &str,
    after_blank: bool,
    start_dropped: impl FnOnce() + 'static,
    given: impl FnOnce() + 'static,
) {
    if after_blank {
        tools.call(
            browser,
            "Page.resetNavigationHistory",
            json!({}),
            move |done| {
                if let Err(why) = done {
                    eprintln!("attn-app: Chromium keeps a restored tab's blank start: {why}");
                }
                start_dropped();
            },
        );
    }
    let (origin, tools_, browser_) = (origin.to_owned(), tools.clone(), browser.clone());
    let at = json!({"expression": "location.origin", "returnByValue": true});
    tools.call(browser, "Runtime.evaluate", at, move |at| {
        let at = at
            .ok()
            .and_then(|at| at["result"]["value"].as_str().map(str::to_owned));
        if at.as_deref() == Some(origin.as_str()) {
            given();
            say_failed(&tools_, &browser_, "Page.disable", json!({}));
        }
    });
}

fn say_failed(tools: &Tools, browser: &Browser, method: &'static str, params: serde_json::Value) {
    tools.call(browser, method, params, move |done| {
        if let Err(why) = done {
            eprintln!("attn-app: restoring session storage, {method} failed: {why}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(tab: &str, value: &str) -> Kept {
        Kept {
            tab: tab.into(),
            origin: "https://example.com".into(),
            items: vec![("draft".into(), value.into())],
        }
    }

    fn tab(id: &str) -> Tab {
        Tab {
            id: id.into(),
            title: String::new(),
            url: "https://example.com/".into(),
            name: String::new(),
            pinned: false,
        }
    }

    fn key(desktop: &str, tile: &str) -> TileKey {
        TileKey {
            desktop: desktop.into(),
            tile: tile.into(),
        }
    }

    #[test]
    fn each_tile_takes_back_once_what_it_last_kept() {
        let folder = tempfile::tempdir().unwrap();
        let tiles = [
            (key("d-1", "t-1"), vec![kept("a", "one"), kept("b", "two")]),
            (key("d-1", "../t-2"), vec![kept("a", "three")]),
            (key("d-1\nt", "3"), vec![kept("a", "four")]),
            (key("d-1", "t-4"), vec![]),
        ];
        for (tile, kept) in &tiles {
            keep(folder.path(), tile, &[self::kept("stale", "old")]);
            keep(folder.path(), tile, kept);
        }
        for (tile, kept) in &tiles {
            assert_eq!(&take(folder.path(), tile), kept, "{tile:?}");
            assert_eq!(take(folder.path(), tile), [], "{tile:?} a second time");
        }
        let left = std::fs::read_dir(folder.path().join(kept::FOLDER))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_tab_that_went_to_another_site_keeps_what_it_holds_there() {
        let there = Kept {
            origin: "https://example.org".into(),
            ..kept("a", "there")
        };
        let mut page = Keeping {
            folder: PathBuf::new(),
            tile: key("d-1", "t-1"),
            kept: vec![kept("a", "before"), kept("b", "waiting")],
            live: Vec::new(),
        };
        page.hold(there.clone());
        let tabs = [tab("a"), tab("b")];
        assert_eq!(
            of_tabs(&tabs, page.kept),
            [Some(there), Some(kept("b", "waiting"))]
        );
    }

    #[test]
    fn a_tile_that_is_gone_leaves_nothing_for_a_new_one_with_its_id() {
        let folder = tempfile::tempdir().unwrap();
        let (stays, gone) = (key("d-1", "t-1"), key("d-2", "t-1"));
        kept::keep_only(folder.path(), &[]);
        for tile in [&stays, &gone] {
            keep(folder.path(), tile, &[kept("a", "one")]);
        }
        kept::keep_only(folder.path(), std::slice::from_ref(&stays));
        assert_eq!(take(folder.path(), &gone), []);
        assert_eq!(take(folder.path(), &stays), [kept("a", "one")]);
    }

    #[test]
    fn a_torn_file_gives_nothing_and_goes() {
        let folder = tempfile::tempdir().unwrap();
        let tile = key("d-1", "t-1");
        keep(folder.path(), &tile, &[kept("a", "one")]);
        std::fs::write(kept::file(folder.path(), &tile), b"[{\"tab\":").unwrap();
        assert_eq!(take(folder.path(), &tile), []);
        assert!(!kept::file(folder.path(), &tile).exists());
    }

    #[test]
    fn each_tab_gets_what_it_kept() {
        let cases = [
            (
                vec!["a", "b", "c"],
                vec![kept("c", "three"), kept("a", "one")],
                vec![Some(kept("a", "one")), None, Some(kept("c", "three"))],
            ),
            (
                vec!["new"],
                vec![kept("old", "one")],
                vec![Some(kept("old", "one"))],
            ),
            (vec!["new", "b"], vec![kept("old", "one")], vec![None, None]),
            (
                vec!["a"],
                vec![kept("a", "one"), kept("b", "two")],
                vec![Some(kept("a", "one"))],
            ),
            (vec!["a", "b"], vec![], vec![None, None]),
            (vec!["a"], vec![], vec![None]),
        ];
        for (ids, kept, want) in cases {
            let tabs: Vec<Tab> = ids.iter().map(|id| tab(id)).collect();
            assert_eq!(of_tabs(&tabs, kept), want, "{ids:?}");
        }
    }
}
