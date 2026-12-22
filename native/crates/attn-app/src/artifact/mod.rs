pub(crate) mod bar;
pub(crate) mod comments;
pub(crate) mod feeds;
pub(crate) mod tile;

use std::collections::HashMap;

use attn_client::TileKey;
use rune::Tx;

use crate::State;
use crate::browser::PageId;

pub(crate) const SETTING: &str = "artifacts_enabled";
const OFF: &str =
    "Artifacts are off: turn them on in Settings › Agents and models › Session defaults";
/// The scheme a page loads an artifact by, from a handler that asks the app's daemon.
pub(crate) const SCHEME: &str = "attn-artifact";

pub(crate) fn is_id(text: &str) -> bool {
    text.strip_prefix("art-").is_some_and(|body| {
        !body.is_empty()
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    })
}

pub(crate) fn link(href: &str) -> Option<(String, Option<String>)> {
    let rest = href.trim().strip_prefix("attn://artifact/")?;
    let (id, at) = split_state(rest);
    is_id(id).then(|| (id.to_owned(), at))
}

fn split_state(text: &str) -> (&str, Option<String>) {
    match text.split_once('#') {
        Some((before, at)) => (before, (!at.is_empty()).then(|| at.to_owned())),
        None => (text, None),
    }
}

fn fragment(at: Option<&str>) -> String {
    at.map(|at| format!("#{at}")).unwrap_or_default()
}

pub(crate) fn page_url(id: &str, pinned: Option<u32>, at: Option<&str>) -> String {
    let path = pinned.map(|n| format!("v/{n}")).unwrap_or_default();
    format!("{SCHEME}://{id}/{path}{}", fragment(at))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) version: Option<u32>,
    pub(crate) state: Option<String>,
}

pub(crate) fn page(url: &str) -> Option<Page> {
    let rest = url.strip_prefix(SCHEME)?.strip_prefix("://")?;
    let (rest, state) = split_state(rest);
    let (id, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !serves(&format!("/{path}")) {
        return None;
    }
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let version = path.strip_prefix("v/").and_then(|n| n.parse().ok());
    is_id(id).then(|| Page {
        id: id.to_owned(),
        version,
        state,
    })
}

pub(crate) fn serves(path: &str) -> bool {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    path == "/"
        || (path.strip_prefix("/v/"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn is_page(url: &str) -> bool {
    page(url).is_some()
}

pub(crate) fn open(
    state: &mut State,
    id: String,
    at: Option<String>,
    in_browser: bool,
    tx: &mut Tx,
) {
    if !on(state, tx) {
        return;
    }
    if !in_browser && crate::asks::panel::shows_web(state) {
        return crate::asks::panel::open_artifact(state, id, at, tx);
    }
    open_in_browser(state, &id, at.as_deref(), tx);
}

pub(crate) fn open_in_browser(state: &mut State, id: &str, at: Option<&str>, tx: &mut Tx) {
    if !on(state, tx) {
        return;
    }
    let port = (state.daemon.daemon())
        .and_then(|daemon| daemon.rsplit_once(':'))
        .map(|(_, port)| port.to_owned());
    let opened = match port {
        Some(port) => {
            let url = format!("http://attn.{id}.localhost:{port}/{}", fragment(at));
            tx.open_url(&url).map_err(|why| why.to_string())
        }
        None => Err("not connected to the daemon".to_owned()),
    };
    if let Err(why) = opened {
        state
            .window
            .notify(format!("Could not open {id}: {why}"), tx);
    }
}

fn on(state: &mut State, tx: &mut Tx) -> bool {
    let on = crate::setting::on(&state.facts.settings, SETTING);
    if !on {
        state.window.notify(OFF.to_owned(), tx);
    }
    on
}

pub(crate) struct Shown {
    pub(crate) id: String,
    pub(crate) state: Option<String>,
    pub(crate) pinned: Option<u32>,
    pub(crate) at_latest: Option<u32>,
    pub(crate) comments: comments::Comments,
}

impl Shown {
    pub(crate) fn new(id: String) -> Self {
        Shown {
            id,
            state: None,
            pinned: None,
            at_latest: None,
            comments: comments::Comments::default(),
        }
    }

    pub(crate) fn url(&self) -> String {
        page_url(&self.id, self.pinned, self.state.as_deref())
    }
}

#[derive(Default)]
pub(crate) struct Artifacts {
    pub(crate) draft_words: HashMap<TileKey, (u64, rune::TextEdit)>,
    unshown_words: rune::TextEdit,
}

impl Artifacts {
    pub(crate) fn clear_ephemeral(&mut self) {
        self.draft_words.clear();
        self.unshown_words = rune::TextEdit::default();
    }
}

pub(crate) fn key(page: &PageId, name: &str) -> String {
    match page {
        PageId::Asks => format!("asks.panel.artifact.{name}"),
        PageId::Tile(tile) => format!("tile.{}.artifact.{name}.{}", tile.tile, tile.desktop),
    }
}

pub(crate) fn with_shown<R>(
    state: &State,
    page: &PageId,
    f: impl FnOnce(&Shown) -> R,
) -> Option<R> {
    match page {
        PageId::Asks => crate::asks::panel::shown_artifact(state).map(f),
        PageId::Tile(key) => {
            let shared = state.shared.artifacts.lock().unwrap();
            shared.tiles.get(key).map(f)
        }
    }
}

pub(crate) fn with_shown_mut<R>(
    state: &mut State,
    page: &PageId,
    f: impl FnOnce(&mut Shown) -> R,
) -> Option<R> {
    match page {
        PageId::Asks => crate::asks::panel::shown_artifact_mut(state).map(f),
        PageId::Tile(key) => {
            let result = {
                let mut shared = state.shared.artifacts.lock().unwrap();
                let out = shared.tiles.get_mut(key).map(f);
                if out.is_some() {
                    shared.revision += 1;
                }
                out
            };
            if result.is_some() {
                state
                    .shared
                    .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
            }
            result
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Holder {
    Ask(String),
    Tile(TileKey),
}

pub(crate) fn holder(state: &State, page: &PageId) -> Option<Holder> {
    match page {
        PageId::Asks => crate::asks::panel::shown_ask(state).map(Holder::Ask),
        PageId::Tile(key) => Some(Holder::Tile(key.clone())),
    }
}

pub(crate) fn with_held_mut<R>(
    state: &mut State,
    holder: &Holder,
    id: &str,
    f: impl FnOnce(&mut Shown) -> R,
) -> Option<R> {
    match holder {
        Holder::Ask(ask) => crate::asks::panel::artifact_of(state, ask, id).map(f),
        Holder::Tile(key) => {
            let result = {
                let mut shared = state.shared.artifacts.lock().unwrap();
                let out = shared.tiles.get_mut(key).filter(|s| s.id == id).map(f);
                if out.is_some() {
                    shared.revision += 1;
                }
                out
            };
            if result.is_some() {
                state
                    .shared
                    .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
            }
            result
        }
    }
}

pub(crate) fn served(state: &mut State, page: &PageId, url: &str, version: u32) -> Option<String> {
    let loaded = self::page(url)?;
    with_shown_mut(state, page, |shown| {
        if shown.id != loaded.id {
            return None;
        }
        if loaded.version.is_none() {
            shown.at_latest = Some(version);
        }
        shown.pinned = Some(version);
        Some(loaded.id.clone())
    })
    .flatten()
}

pub(crate) fn located(state: &mut State, page: &PageId, url: &str) {
    let Some(at) = self::page(url) else {
        return;
    };
    with_shown_mut(state, page, |shown| {
        if shown.id == at.id {
            shown.state = at.state;
        }
    });
}

pub(crate) fn offered(state: &State, page: &PageId) -> Option<u32> {
    let (id, pinned) = with_shown(state, page, |shown| (shown.id.clone(), shown.pinned))?;
    let feed = state.shared.artifact_feed(&id)?;
    let latest = feed.latest.filter(|_| !feed.withdrawn)?;
    (latest > pinned?).then_some(latest)
}

pub(crate) fn load_offered(state: &mut State, page: &PageId) -> bool {
    let Some(version) = offered(state, page) else {
        return false;
    };
    with_shown_mut(state, page, |shown| {
        shown.pinned = Some(version);
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    type Named<'a> = Option<(&'a str, Option<&'a str>)>;

    #[test]
    fn a_link_names_an_artifact_by_its_id_and_the_state_it_opens_in() {
        let cases: [(&str, Named); 9] = [
            ("attn://artifact/art-m0qake", Some(("art-m0qake", None))),
            (
                "attn://artifact/art-m0qake#b",
                Some(("art-m0qake", Some("b"))),
            ),
            (" attn://artifact/art-7x#", Some(("art-7x", None))),
            ("attn://artifact/art-", None),
            ("attn://artifact/art-M0QAKE", None),
            ("attn://artifact/art-m0/v/2", None),
            ("attn://artifact/page", None),
            ("attn://seed/art-m0qake", None),
            ("https://art-m0qake.localhost/", None),
        ];
        for (href, named) in cases {
            let want = named.map(|(id, at)| (id.to_owned(), at.map(str::to_owned)));
            assert_eq!(link(href), want, "{href}");
        }
    }

    #[test]
    fn a_page_address_names_the_artifact_its_version_and_its_state() {
        let cases: [(Option<u32>, Option<&str>, &str); 4] = [
            (None, None, "attn-artifact://art-a1/"),
            (None, Some("b"), "attn-artifact://art-a1/#b"),
            (Some(3), None, "attn-artifact://art-a1/v/3"),
            (Some(12), Some("s1"), "attn-artifact://art-a1/v/12#s1"),
        ];
        for (pinned, at, url) in cases {
            assert_eq!(page_url("art-a1", pinned, at), url);
            let read = page(url).expect(url);
            assert_eq!(
                (read.id.as_str(), read.version, read.state.as_deref()),
                ("art-a1", pinned, at)
            );
        }
        assert_eq!(page("https://art-a1.localhost/"), None);
        assert_eq!(page("attn-artifact://seed/"), None);
        assert_eq!(page("attn-artifact://art-a1/events"), None);
        let paths = [
            ("/", true),
            ("/?embed=1", true),
            ("/v/12", true),
            ("/v/3?x", true),
            ("/v/", false),
            ("/v/3a", false),
            ("/v/3/", false),
            ("/events", false),
            ("", false),
        ];
        for (path, served_there) in paths {
            assert_eq!(serves(path), served_there, "{path}");
        }
    }
}
