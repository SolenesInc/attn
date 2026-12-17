use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use attn_client::TileKey;
use rune::{Chord, Key, KeyEvent, KeyPlatform};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Tile(TileKey),
    Asks,
}

pub trait BrowserHost {
    fn open(&mut self, page: &PageId, tabs: &[Tab], shown: usize);
    fn open_tab(&mut self, page: &PageId, tab: Tab);
    fn tab_count(&self, page: &PageId) -> usize;
    fn select_tab(&mut self, page: &PageId, index: usize);
    fn close_tab(&mut self, page: &PageId, index: usize);
    fn navigate(&mut self, page: &PageId, url: &str);
    fn reload(&mut self, page: &PageId);
    fn back(&mut self, page: &PageId);
    fn forward(&mut self, page: &PageId);
    fn zoom(&mut self, page: &PageId, toward: crate::keymap::Zoom);
    fn close(&mut self, page: &PageId);
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool;
    fn focus(&mut self, page: &PageId, focused: bool);
    fn control(&mut self, page: &PageId, request: Control);
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        let _ = (page, layer);
    }
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        let _ = (page, reply, outcome);
    }
    fn quit(&mut self) {}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub window: Option<String>,
    pub frame: [f32; 4],
    pub visible: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub request_id: String,
    pub action: String,
    pub params: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Located {
        page: PageId,
        url: String,
    },
    Focused {
        page: PageId,
    },
    Answered {
        request_id: String,
        result: Result<String, String>,
    },
    Alerted {
        page: PageId,
        tab: u64,
    },
    Abandoned {
        request_id: String,
        reason: String,
    },
    OpenExternal {
        url: String,
    },
    OpenTab {
        page: PageId,
        url: String,
    },
    FrameWindow {
        tile: TileKey,
        url: String,
    },
    Tabs {
        page: PageId,
        tabs: Vec<Tab>,
        shown: usize,
    },
    Served {
        page: PageId,
        url: String,
        version: u32,
    },
    Picked {
        page: PageId,
        pick: Pick,
    },
    PickLayerLoaded {
        page: PageId,
    },
    Proposed {
        page: PageId,
        url: String,
        proposal: Proposal,
        reply: u64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
}

impl Tab {
    pub fn at(url: &str) -> Tab {
        Tab {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            url: url.to_owned(),
        }
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickLayer {
    Off,
    Armed,
    Marked,
    Held,
}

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

pub struct Alert {
    pub kind: AlertKind,
    pub message: String,
    pub default_text: Option<String>,
    pub close: Box<dyn FnOnce(Option<String>)>,
}

#[derive(Default)]
struct TabActing {
    running: HashSet<String>,
    alert: Option<Alert>,
    typed: Option<String>,
}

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

pub fn use_host(host: Box<dyn BrowserHost>) {
    HOST.with_borrow_mut(|slot| *slot = Some(host));
}

pub fn hosts_pages() -> bool {
    HOST.with_borrow(Option::is_some)
}

pub fn hear(heard: Heard) {
    HEARD.with_borrow_mut(|all| all.push(heard));
}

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

pub fn page_alert(page: &PageId, alert: Alert) -> Option<Alert> {
    let tab = ACTING.with_borrow(|acting| acting.get(page).map_or(0, |on_page| on_page.shown));
    page_alert_in_tab(page, tab, alert)
}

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

pub fn set_shown_tab(page: &PageId, tab: u64) {
    ACTING.with_borrow_mut(|acting| {
        acting.entry(page.clone()).or_default().shown = tab;
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEdit {
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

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

pub(super) fn forget_shown_tab(page: &PageId) -> Vec<String> {
    let shown = ACTING.with_borrow(|acting| acting.get(page).map_or(0, |on_page| on_page.shown));
    forget_tab(page, shown)
}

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
