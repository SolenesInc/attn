//! The seam between the pages of browser tiles and the Asks panel and the web engine that runs
//! them: `WKWebView` in the macOS app, a scripted engine in wire tests, none on Linux.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use attn_client::TileKey;
use rune::{Chord, Key, KeyEvent, KeyPlatform};
use serde_json::{Map, Value};

/// Which page: a browser tile's, or the one the Asks panel shows an ask's web pages in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Tile(TileKey),
    Asks,
}

/// A web engine that holds one page per browser tile, and one for the Asks panel, as native views over the window that
/// shows the tile: the main window, or the tile window it popped out into.
pub trait BrowserHost {
    /// Makes the page for `page`, hidden, with `tabs` in order, and shows and loads
    /// `tabs[shown]`. Every other tab loads only when it is first shown, so until then it costs
    /// no web content process.
    fn open(&mut self, page: &PageId, tabs: &[Tab], shown: usize);
    /// Loads `tab` in a new tab of the page, behind the tab it shows. The page tells the window
    /// its tabs through [`Heard::Tabs`].
    fn open_tab(&mut self, page: &PageId, tab: Tab);
    /// Shows the page's tab at `index`: it takes the shown tab's place, keyboard and actions.
    fn select_tab(&mut self, page: &PageId, index: usize);
    /// Frees the page's tab at `index`; closing the shown tab shows the one after it.
    fn close_tab(&mut self, page: &PageId, index: usize);
    fn navigate(&mut self, page: &PageId, url: &str);
    fn reload(&mut self, page: &PageId);
    /// Goes back one page in the page's history, if it has one.
    fn back(&mut self, page: &PageId);
    fn forward(&mut self, page: &PageId);
    fn zoom(&mut self, page: &PageId, toward: crate::keymap::Zoom);
    /// Frees the page, so its web content process ends.
    fn close(&mut self, page: &PageId);
    /// Shows the page over `at` in `at`'s window, clipped to `at`'s visible part, or hides it.
    /// A page moves between windows with its history and state intact. Returns `false` when `at`
    /// names a window the host has not adopted yet.
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool;
    /// Hands the keyboard to the page, or takes it back for the window.
    fn focus(&mut self, page: &PageId, focused: bool);
    /// Runs an agent's action on the page. The answer comes back through [`hear`] as
    /// [`Heard::Answered`].
    fn control(&mut self, page: &PageId, request: Control);
    /// Tells the pick layer of the page's artifact what to do; the layer keeps it until told
    /// otherwise, and asks again through [`Heard::PickLayerLoaded`] each time a document loads.
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        let _ = (page, layer);
    }
    /// Settles the promise the page's `window.attn.answer` call `reply` gave its artifact: kept
    /// when the app shows the proposal, else rejected with why not.
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        let _ = (page, reply, outcome);
    }
    /// The app quits: before the process ends, the engine keeps what the pages carry to the
    /// next launch.
    fn quit(&mut self) {}
}

/// Where a shown page sits, in window points: in the main window, or in the tile window with
/// this key; `frame` is the whole page area, `visible` the part of it the window does not clip
/// away.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub window: Option<String>,
    pub frame: [f32; 4],
    pub visible: [f32; 4],
}

/// An agent's `attn browser` action, as the daemon relays it.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub request_id: String,
    pub action: String,
    pub params: Map<String, Value>,
}

/// What a page tells the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The page is at `url` now, by a link, a redirect, history or the page's own script.
    Located { page: PageId, url: String },
    /// A click or a key gave the page the keyboard.
    Focused { page: PageId },
    /// The answer to the [`Control`] with this id: its JSON data, or why it failed.
    Answered {
        request_id: String,
        result: Result<String, String>,
    },
    /// The page opened a dialog while agents' actions ran on it: those actions end, and the
    /// agent answers the dialog.
    Alerted { page: PageId, tab: u64 },
    /// An in-flight agent action was abandoned because its tab or page closed.
    Abandoned { request_id: String, reason: String },
    /// A Shift-Command-click on a link in a page asked to open `url` in the default browser.
    OpenExternal { url: String },
    /// A Command-click or a middle-click on a link in a page asked to open `url` in a new tab.
    OpenTab { page: PageId, url: String },
    /// The page's tabs, in order, and which of them it shows, each time one opens, closes,
    /// shows or changes its title or address.
    Tabs {
        page: PageId,
        tabs: Vec<Tab>,
        shown: usize,
    },
    /// The page loaded `url`, an artifact's address, at the artifact's `version`.
    Served {
        page: PageId,
        url: String,
        version: u32,
    },
    /// The person clicked an element of the page's artifact while its pick layer was armed.
    Picked { page: PageId, pick: Pick },
    /// The pick layer of a new document of the page's artifact loaded, doing nothing until the
    /// app tells it what to do.
    PickLayerLoaded { page: PageId },
    /// The page's document at `url` proposed an answer to a question of the ask its artifact was
    /// opened from, by the call the host numbered `reply`.
    Proposed {
        page: PageId,
        url: String,
        proposal: Proposal,
        reply: u64,
    },
}

/// One tab of a page, as its strip names it. Its id comes with it when it opens and stays
/// with it across restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
}

impl Tab {
    /// A new tab at `url`, with an id of its own and no title yet.
    pub fn at(url: &str) -> Tab {
        Tab {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            url: url.to_owned(),
        }
    }
}

/// An answer an artifact proposes with `window.attn.answer`: to the question with `question`'s
/// key, one of its choices or a written answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub question: String,
    pub answer: Proposed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proposed {
    Choice(String),
    Text(String),
}

/// What the pick layer of an artifact does, as the app alone decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickLayer {
    /// No click picks and nothing is outlined.
    Off,
    /// Each click the person makes reaches only the layer, which outlines the element under it
    /// and reports it as a pick; nothing is outlined until then.
    Armed,
    /// As armed, with the element picked last outlined until a click picks another.
    Marked,
    /// Clicks reach only the layer and pick nothing, and the element picked last stays outlined.
    Held,
}

/// The element a pick found: its visible text, a short CSS path to it, its box and the size of
/// the window it was seen in, in CSS pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub text: String,
    pub path: String,
    pub rect: [i64; 4],
    pub window: [i64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Alert,
    Confirm,
    Prompt,
}

/// A dialog a page's script opened with `alert`, `confirm` or `prompt`.
pub struct Alert {
    pub kind: AlertKind,
    pub message: String,
    pub default_text: Option<String>,
    /// Closes the dialog: accepted with the prompt's text, or dismissed with `None`.
    pub close: Box<dyn FnOnce(Option<String>)>,
}

/// What agents are doing on one tab of a page.
#[derive(Default)]
struct TabActing {
    running: HashSet<String>,
    alert: Option<Alert>,
    typed: Option<String>,
}

/// What agents are doing across the tabs of one page, and which tab is shown.
#[derive(Default)]
struct Acting {
    shown: u64,
    tabs: HashMap<u64, TabActing>,
}

thread_local! {
    static HOST: RefCell<Option<Box<dyn BrowserHost>>> = const { RefCell::new(None) };
    static HEARD: RefCell<Vec<Heard>> = const { RefCell::new(Vec::new()) };
    static ACTING: RefCell<HashMap<PageId, Acting>> = RefCell::new(HashMap::new());
    static CLAIMED: RefCell<Vec<Chord>> = const { RefCell::new(Vec::new()) };
}

/// Runs browser tiles' pages on `host`, for the windows on this thread.
pub fn use_host(host: Box<dyn BrowserHost>) {
    HOST.with_borrow_mut(|slot| *slot = Some(host));
}

/// Whether this thread runs pages: false where no engine is, such as on Linux.
pub fn hosts_pages() -> bool {
    HOST.with_borrow(Option::is_some)
}

/// Hands `heard` to the window, which takes it at its next frame. The host wakes the window.
pub fn hear(heard: Heard) {
    HEARD.with_borrow_mut(|all| all.push(heard));
}

/// The app quits: the pages keep what they carry to the next launch, such as sign-ins.
pub fn quit() {
    with_host(|host| host.quit());
}

pub(super) fn with_host(f: impl FnOnce(&mut dyn BrowserHost)) {
    HOST.with_borrow_mut(|slot| {
        if let Some(host) = slot.as_deref_mut() {
            f(host);
        }
    });
}

pub(super) fn place(page: &PageId, at: Option<Placement>) -> bool {
    HOST.with_borrow_mut(|slot| slot.as_deref_mut().is_some_and(|host| host.place(page, at)))
}

pub(super) fn take_heard() -> Vec<Heard> {
    HEARD.with_borrow_mut(std::mem::take)
}

/// A page's script opened `alert` on its shown tab. While an agent's action runs on that tab the
/// agent answers it and this keeps it; otherwise it comes back for the host to show the person.
pub fn page_alert(page: &PageId, alert: Alert) -> Option<Alert> {
    let tab = ACTING.with_borrow(|acting| acting.get(page).map_or(0, |on_page| on_page.shown));
    page_alert_in_tab(page, tab, alert)
}

/// A page's script opened `alert` on `tab`. While an agent's action runs on that tab the agent
/// answers it and this keeps it; otherwise it comes back for the host to show the person.
pub fn page_alert_in_tab(page: &PageId, tab: u64, alert: Alert) -> Option<Alert> {
    let acting = ACTING.with_borrow(|acting| {
        acting
            .get(page)
            .and_then(|on_page| on_page.tabs.get(&tab))
            .is_some_and(|on_tab| !on_tab.running.is_empty())
    });
    if !acting {
        return Some(alert);
    }
    let earlier = ACTING.with_borrow_mut(|acting| {
        let on_tab = acting
            .entry(page.clone())
            .or_default()
            .tabs
            .entry(tab)
            .or_default();
        on_tab.typed = None;
        on_tab.alert.replace(alert)
    });
    if let Some(earlier) = earlier {
        (earlier.close)(None);
    }
    hear(Heard::Alerted {
        page: page.clone(),
        tab,
    });
    None
}

/// Records which tab of `page` is currently shown, so subsequent actions and alert commands
/// target that tab.
pub fn set_shown_tab(page: &PageId, tab: u64) {
    ACTING.with_borrow_mut(|acting| {
        acting.entry(page.clone()).or_default().shown = tab;
    });
}

/// An edit key a focused page keeps for itself, as a web page's own Edit menu would run it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEdit {
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// The edit `ev` asks of a focused page: Command with a, c, x, v or z, and Shift-Command-Z.
pub fn page_edit(ev: &KeyEvent) -> Option<PageEdit> {
    let Key::Command(c) = ev.key else {
        return None;
    };
    if ev.mods.alt || (KeyPlatform::current() == KeyPlatform::Mac && ev.mods.ctrl) {
        return None;
    }
    match (c, ev.mods.shift) {
        ('a', false) => Some(PageEdit::SelectAll),
        ('c', false) => Some(PageEdit::Copy),
        ('x', false) => Some(PageEdit::Cut),
        ('v', false) => Some(PageEdit::Paste),
        ('z', false) => Some(PageEdit::Undo),
        ('z', true) => Some(PageEdit::Redo),
        _ => None,
    }
}

/// Whether the window takes `ev` from a focused page: a key attn binds to an action the page
/// does not keep, other than the page's edit keys.
pub fn claims_key(ev: &KeyEvent) -> bool {
    page_edit(ev).is_none()
        && CLAIMED.with_borrow(|claimed| {
            claimed
                .iter()
                .any(|chord| chord.matches_on(ev, KeyPlatform::current()))
        })
}

pub(super) fn claim_keys(chords: Vec<Chord>) {
    CLAIMED.with_borrow_mut(|claimed| *claimed = chords);
}

/// Runs an agent's action on the page's shown tab; its dialogs are the agent's until it is
/// answered.
pub(super) fn run(page: &PageId, request: Control) {
    ACTING.with_borrow_mut(|acting| {
        let on_page = acting.entry(page.clone()).or_default();
        let shown = on_page.shown;
        on_page
            .tabs
            .entry(shown)
            .or_default()
            .running
            .insert(request.request_id.clone());
    });
    with_host(|h| h.control(page, request));
}

/// The action with this id answered: false when a dialog or teardown ended it first.
pub(super) fn settle(request_id: &str) -> bool {
    ACTING.with_borrow_mut(|acting| {
        acting.values_mut().any(|on_page| {
            on_page
                .tabs
                .values_mut()
                .any(|on_tab| on_tab.running.remove(request_id))
        })
    })
}

/// Ends every action running on `tab` of `page`, by their ids.
pub(super) fn interrupt(page: &PageId, tab: u64) -> Vec<String> {
    ACTING.with_borrow_mut(|acting| {
        acting
            .get_mut(page)
            .and_then(|on_page| on_page.tabs.get_mut(&tab))
            .map(|on_tab| on_tab.running.drain().collect())
            .unwrap_or_default()
    })
}

pub(super) fn alert_text(page: &PageId) -> Option<String> {
    ACTING.with_borrow(|acting| {
        let on_page = acting.get(page)?;
        Some(
            on_page
                .tabs
                .get(&on_page.shown)?
                .alert
                .as_ref()?
                .message
                .clone(),
        )
    })
}

/// Types `text` into the shown tab's open prompt; false when no prompt is open.
pub(super) fn type_alert(page: &PageId, text: &str) -> bool {
    ACTING.with_borrow_mut(|acting| {
        let Some(on_page) = acting.get_mut(page) else {
            return false;
        };
        let shown = on_page.shown;
        let Some(on_tab) = on_page.tabs.get_mut(&shown) else {
            return false;
        };
        let prompt = on_tab
            .alert
            .as_ref()
            .is_some_and(|a| a.kind == AlertKind::Prompt);
        if prompt {
            on_tab.typed = Some(text.to_owned());
        }
        prompt
    })
}

/// Accepts or dismisses the shown tab's open dialog; false when none is open.
pub(super) fn close_alert(page: &PageId, accept: bool) -> bool {
    let taken = ACTING.with_borrow_mut(|acting| {
        let on_page = acting.get_mut(page)?;
        let shown = on_page.shown;
        let on_tab = on_page.tabs.get_mut(&shown)?;
        let alert = on_tab.alert.take()?;
        let typed = on_tab.typed.take();
        Some((alert, typed))
    });
    let Some((alert, typed)) = taken else {
        return false;
    };
    let text = accept.then(|| typed.or(alert.default_text).unwrap_or_default());
    (alert.close)(text);
    true
}

/// Dismisses any open dialog on `tab` of `page` and returns its abandoned running request ids.
pub fn forget_tab(page: &PageId, tab: u64) -> Vec<String> {
    let gone = ACTING.with_borrow_mut(|acting| {
        acting
            .get_mut(page)
            .and_then(|on_page| on_page.tabs.remove(&tab))
    });
    let Some(gone) = gone else {
        return Vec::new();
    };
    if let Some(alert) = gone.alert {
        (alert.close)(None);
    }
    gone.running.into_iter().collect()
}

/// Dismisses any open dialog on `page`'s shown tab and returns its abandoned running request ids.
pub(super) fn forget_shown_tab(page: &PageId) -> Vec<String> {
    let shown = ACTING.with_borrow(|acting| acting.get(page).map_or(0, |on_page| on_page.shown));
    forget_tab(page, shown)
}

/// The page is gone: every tab's open dialog is dismissed and all abandoned running request ids
/// are returned.
pub(super) fn forget(page: &PageId) -> Vec<String> {
    let gone = ACTING.with_borrow_mut(|acting| acting.remove(page));
    let Some(gone) = gone else {
        return Vec::new();
    };
    let mut abandoned = Vec::new();
    let mut alerts = Vec::new();
    for (_, on_tab) in gone.tabs {
        abandoned.extend(on_tab.running);
        if let Some(alert) = on_tab.alert {
            alerts.push(alert);
        }
    }
    for alert in alerts {
        (alert.close)(None);
    }
    abandoned
}
