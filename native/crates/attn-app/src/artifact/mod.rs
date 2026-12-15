//! Artifacts linked as `attn://artifact/<id>`: where a press opens one, and the artifact view of
//! each page that shows one, which every event of that page reaches, whichever holder has the
//! page.

pub(crate) mod bar;
pub(crate) mod comments;
pub(crate) mod feeds;

use attn_client::TileKey;
use rune::Tx;

use crate::State;
use crate::browser::PageId;

pub(crate) const SETTING: &str = "artifacts_enabled";
const OFF: &str =
    "Artifacts are off: turn them on in Settings › Agents and models › Session defaults";
/// The scheme a page loads an artifact by, from a handler that asks the app's daemon.
pub(crate) const SCHEME: &str = "attn-artifact";

/// Whether `text` is an artifact's id, such as `art-m0qake`.
pub(crate) fn is_id(text: &str) -> bool {
    text.strip_prefix("art-").is_some_and(|body| {
        !body.is_empty()
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
    })
}

/// The artifact an `attn://artifact/<id>[#state]` link names, and the state it opens in.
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

/// The address a page loads artifact `id` at: its version `pinned`, or its latest
/// before one is pinned, in state `at`.
pub(crate) fn page_url(id: &str, pinned: Option<u32>, at: Option<&str>) -> String {
    let path = pinned.map(|n| format!("v/{n}")).unwrap_or_default();
    format!("{SCHEME}://{id}/{path}{}", fragment(at))
}

/// An artifact's address as a page loads it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) id: String,
    pub(crate) version: Option<u32>,
    pub(crate) state: Option<String>,
}

/// The artifact, version and state the page address `url` names.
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

/// Whether the daemon serves an artifact's page at `path`: its latest version at `/` or one
/// version at `/v/<n>`, whatever query follows.
pub(crate) fn serves(path: &str) -> bool {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    path == "/"
        || (path.strip_prefix("/v/"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `url` is an artifact's page address, which the Mac app's web view loads with a
/// configuration of its own.
pub(crate) fn is_page(url: &str) -> bool {
    page(url).is_some()
}

/// Opens artifact `id` in state `at` from a link: in the panel's page while Asks shows web
/// pages, else, or when `in_browser`, in the default browser.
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

/// Opens artifact `id` in state `at` in the default browser, at the address the app's daemon
/// serves it on.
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

/// Whether artifacts are on; when they are off the person hears how to turn them on.
fn on(state: &mut State, tx: &mut Tx) -> bool {
    let on = crate::setting::on(&state.facts.settings, SETTING);
    if !on {
        state.window.notify(OFF.to_owned(), tx);
    }
    on
}

/// What one page shows of one artifact: the state its link named or its own script moved it to,
/// the version the page shows once it loaded one, the version it loaded at the artifact's latest
/// address before one was pinned, and the comments being gathered on it.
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

    /// The address the page loads: the version it pinned, or the latest before it pins one.
    pub(crate) fn url(&self) -> String {
        page_url(&self.id, self.pinned, self.state.as_deref())
    }
}

/// The artifacts a window shows: what the app's daemon says of each, and the words a comment
/// box edits once the view that drew it is gone.
#[derive(Default)]
pub(crate) struct Artifacts {
    pub(crate) feeds: feeds::Feeds,
    unshown_words: rune::TextEdit,
}

/// The artifact view of `page`, while it shows an artifact.
pub(crate) fn shown<'a>(state: &'a State, page: &PageId) -> Option<&'a Shown> {
    match page {
        PageId::Asks => crate::asks::panel::shown_artifact(state),
        PageId::Tile(_) => None,
    }
}

pub(crate) fn shown_mut<'a>(state: &'a mut State, page: &PageId) -> Option<&'a mut Shown> {
    match page {
        PageId::Asks => crate::asks::panel::shown_artifact_mut(state),
        PageId::Tile(_) => None,
    }
}

/// Who holds a page's artifact view, by which it is found again once the page shows another.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Holder {
    Ask(String),
    Tile(TileKey),
}

/// The holder of `page` now: the ask on screen for the Asks panel's page.
pub(crate) fn holder(state: &State, page: &PageId) -> Option<Holder> {
    match page {
        PageId::Asks => crate::asks::panel::shown_ask(state).map(Holder::Ask),
        PageId::Tile(key) => Some(Holder::Tile(key.clone())),
    }
}

/// The view of artifact `id` that `holder` keeps, shown or not.
pub(crate) fn held_mut<'a>(
    state: &'a mut State,
    holder: &Holder,
    id: &str,
) -> Option<&'a mut Shown> {
    match holder {
        Holder::Ask(ask) => crate::asks::panel::artifact_of(state, ask, id),
        Holder::Tile(_) => None,
    }
}

/// `page` loaded `url`, an artifact's address, at `version`: its view keeps showing that
/// version, though the agent publishes another. Gives the artifact whose view took it.
pub(crate) fn served(state: &mut State, page: &PageId, url: &str, version: u32) -> Option<String> {
    let loaded = self::page(url)?;
    let shown = shown_mut(state, page).filter(|shown| shown.id == loaded.id)?;
    if loaded.version.is_none() {
        shown.at_latest = Some(version);
    }
    shown.pinned = Some(version);
    Some(loaded.id)
}

/// `page` is at `url` now, an artifact's address its own script may change the state of: its
/// view keeps that state.
pub(crate) fn located(state: &mut State, page: &PageId, url: &str) {
    let Some(at) = self::page(url) else {
        return;
    };
    if let Some(shown) = shown_mut(state, page).filter(|shown| shown.id == at.id) {
        shown.state = at.state;
    }
}

/// The later version of the artifact `page` shows that its agent published, which the view
/// offers to load.
pub(crate) fn offered(state: &State, page: &PageId) -> Option<u32> {
    let shown = shown(state, page)?;
    let feed = state.window.artifacts.feeds.of(&shown.id)?;
    let latest = feed.latest.filter(|_| !feed.withdrawn)?;
    (latest > shown.pinned?).then_some(latest)
}

/// Loads the version the view of `page` offers, keeping the artifact's state; false when it
/// offers none.
pub(crate) fn load_offered(state: &mut State, page: &PageId) -> bool {
    let Some(version) = offered(state, page) else {
        return false;
    };
    if let Some(shown) = shown_mut(state, page) {
        shown.pinned = Some(version);
    }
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
