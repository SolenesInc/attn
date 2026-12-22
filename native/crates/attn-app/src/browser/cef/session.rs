use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use attn_client::TileKey;
use cef::Browser;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::super::Tab;
use super::super::mac::CONTROL_WORLD;
use super::agent::{self, Tools};
use super::run;

const FOLDER: &str = "attn-session-storage";
/// Where a restored tab starts, so its page has a renderer to take the script that gives it back
/// what it kept: a tab made with no address had none, and never answered.
pub(super) const BLANK: &str = "about:blank";

/// The longest a quit waits for its pages to hand over their session storage. Each answered in
/// 1 ms in Chrome 159; a page whose script hangs never answers.
const LONGEST_READ_SECONDS: f64 = 0.5;

const READ: &str = "(() => {
    const items = [];
    for (let i = 0; i < sessionStorage.length; i++) {
        const key = sessionStorage.key(i);
        items.push([key, sessionStorage.getItem(key)]);
    }
    return { origin: location.origin, items };
})()";

/// A tab's session storage, as a quit leaves it for the tab's next launch: the items its main
/// frame's origin held.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Kept {
    #[serde(default)]
    pub tab: String,
    pub origin: String,
    pub items: Vec<(String, String)>,
}

/// A tile's tabs as a quit finds them: what they kept and have not given back yet, and the live
/// tabs to read.
pub(super) struct Keeping {
    pub folder: PathBuf,
    pub tile: TileKey,
    pub kept: Vec<Kept>,
    pub live: Vec<(String, Tools, Browser)>,
}

fn file(folder: &Path, tile: &TileKey) -> PathBuf {
    let name = Sha256::digest(format!("{}\n{}", tile.desktop, tile.tile));
    folder.join(FOLDER).join(format!("{name:x}.json"))
}

/// Takes what a tile's tabs kept out of its Chromium profile's folder, so a page opened again
/// in this run of the app starts empty, as Chrome's does.
pub(super) fn take(folder: &Path, tile: &TileKey) -> Vec<Kept> {
    let path = file(folder, tile);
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
    let path = file(folder, tile);
    if kept.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let written = serde_json::to_vec(kept)
        .map_err(|why| why.to_string())
        .and_then(|bytes| {
            std::fs::create_dir_all(folder.join(FOLDER))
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

/// What each of a tile's tabs kept: by tab id, or, for a tile of one tab, whose id is new at
/// each launch, what its one tab kept.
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

/// A quit's keeping of its tiles' session storage, written once every live tab has answered or
/// `LONGEST_READ_SECONDS` have passed.
struct Quit {
    tiles: RefCell<Vec<Keeping>>,
    left: Cell<usize>,
    then: Cell<Option<Box<dyn FnOnce()>>>,
}

impl Quit {
    fn finish(self: &Rc<Self>) {
        let Some(then) = self.then.take() else {
            return;
        };
        let quit = self.clone();
        run::after(0.0, move || {
            for tile in quit.tiles.borrow().iter() {
                keep(&tile.folder, &tile.tile, &tile.kept);
            }
            then();
        });
    }
}

/// Reads the live tabs' session storage and leaves each tile's in its profile's folder, then
/// runs `then` from the run loop.
pub(super) fn keep_all(tiles: Vec<Keeping>, then: Box<dyn FnOnce()>) {
    let reads: Vec<(usize, String, Tools, Browser)> = (tiles.iter().enumerate())
        .flat_map(|(at, tile)| {
            (tile.live.iter())
                .map(move |(tab, tools, browser)| (at, tab.clone(), tools.clone(), browser.clone()))
        })
        .collect();
    let quit = Rc::new(Quit {
        tiles: RefCell::new(tiles),
        left: Cell::new(reads.len()),
        then: Cell::new(Some(then)),
    });
    if reads.is_empty() {
        return quit.finish();
    }
    let late = quit.clone();
    run::after(LONGEST_READ_SECONDS, move || late.finish());
    for (at, tab, tools, browser) in reads {
        let quit = quit.clone();
        read(&tools, &browser, tab, move |kept| {
            quit.tiles.borrow_mut()[at].kept.extend(kept);
            quit.left.set(quit.left.get() - 1);
            if quit.left.get() == 0 {
                quit.finish();
            }
        });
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
/// drops that start from the tab's history. When the page is of `origin`, it has its storage
/// back: `given` runs, and the page's events go off, which ends the script.
pub(super) fn arrived(
    tools: &Tools,
    browser: &Browser,
    origin: &str,
    after_blank: bool,
    given: impl FnOnce() + 'static,
) {
    if after_blank {
        say_failed(tools, browser, "Page.resetNavigationHistory", json!({}));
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
        let left = std::fs::read_dir(folder.path().join(FOLDER))
            .unwrap()
            .count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_torn_file_gives_nothing_and_goes() {
        let folder = tempfile::tempdir().unwrap();
        let tile = key("d-1", "t-1");
        keep(folder.path(), &tile, &[kept("a", "one")]);
        std::fs::write(file(folder.path(), &tile), b"[{\"tab\":").unwrap();
        assert_eq!(take(folder.path(), &tile), []);
        assert!(!file(folder.path(), &tile).exists());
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
