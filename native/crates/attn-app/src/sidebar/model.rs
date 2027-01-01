use std::collections::{HashMap, HashSet};

use attn_client::Desktop;
use attn_client::layout::StoredTab;
use attn_client::{Facts, TileKey};
use attn_protocol::{Harness, Session, SessionID};
pub use attn_ui::blocks::AgentState;
use attn_ui::system::{TreeLines, Unread};
use serde_json::Value;

use crate::asks::OpenAsks;
use crate::desktop::chain::Dispatchers;
use crate::tile_kinds::{Mark, TileKind};

use super::tab_folds::TabFolds;
use crate::browser::unread;

/// Desktops 1 to 9 have their own shortcut slot; the rest number on from 10.
const SHORTCUT_SLOTS: i64 = 9;

pub fn agent_state(session: &Session) -> AgentState {
    match AgentState::parse(session.state.as_str()) {
        AgentState::Idle | AgentState::WaitingInput
            if session.failure.is_some() || session.pick_failure.is_some() =>
        {
            AgentState::Failed
        }
        state => state,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AgentRow {
    pub id: SessionID,
    pub agent: String,
    pub name: String,
    pub harness: String,
    pub state: AgentState,
    pub priority: bool,
    pub owed: bool,
    pub selected: bool,
    pub settling: Settling,
    pub asks: usize,
    pub pr: Option<crate::desktop::provenance::Badge>,
    pub chief: bool,
    pub unknown_because: Option<&'static str>,
    pub run: Option<crate::desktop::provenance::Run>,
    pub settle_run: bool,
    pub offline: bool,
    pub chain: Option<Box<crate::desktop::chain::Trigger>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Settling {
    #[default]
    Off,
    Counting(String),
    Held,
}

impl Settling {
    pub fn of(session: &Session) -> Settling {
        match &session.auto_settle_fires_at {
            Some(at) if !at.is_empty() => Settling::Counting(at.clone()),
            _ if session.auto_settle_held == Some(true) => Settling::Held,
            _ => Settling::Off,
        }
    }
}

impl AgentRow {
    pub fn of(session: &Session, facts: &Facts, selected: bool) -> AgentRow {
        let harnesses = &facts.harnesses;
        AgentRow {
            id: session.id.clone(),
            agent: session.agent.clone(),
            name: display_name(session, harnesses),
            harness: harness_label(harnesses, &session.agent),
            state: super::bots::shown_state(facts, session),
            priority: session.priority == Some(true),
            owed: session.turn_owed == Some(true),
            selected,
            settling: Settling::Off,
            asks: 0,
            pr: crate::desktop::provenance::badge(session),
            chief: session.chief_of_staff == Some(true),
            run: crate::desktop::provenance::run(session),
            settle_run: false,
            offline: crate::outpost::offline(session, facts),
            chain: None,
            unknown_because: (session.state == attn_protocol::SessionState::Unknown)
                .then(|| unknown_reason(session.state_reason.as_deref()))
                .flatten(),
        }
    }

    pub(crate) fn asking(mut self, open_asks: &OpenAsks, session: &Session) -> AgentRow {
        self.asks = open_asks.of_session(session).count();
        self
    }

    pub(crate) fn chained(mut self, dispatchers: &Dispatchers, session: &Session) -> AgentRow {
        self.chain = dispatchers.trigger(session).map(Box::new);
        self
    }

    pub fn off_screen(mut self, session: &Session) -> AgentRow {
        self.settling = match Settling::of(session) {
            Settling::Counting(_) if self.offline => Settling::Held,
            settling => settling,
        };
        self
    }

    pub fn lead(&self) -> String {
        if self.offline {
            return "offline".into();
        }
        format!(
            "{} · {}",
            self.harness,
            self.unknown_because.unwrap_or(self.state.spoken())
        )
    }

    pub fn hover(&self) -> String {
        match (self.unknown_because, self.state) {
            (Some(why), _) => format!("{} · {why}", self.harness),
            (None, AgentState::Recoverable) => {
                format!("{} · Session will be recovered when opened", self.harness)
            }
            (None, _) => self.harness.clone(),
        }
    }
}

fn unknown_reason(reason: Option<&str>) -> Option<&'static str> {
    match reason? {
        "stuck" => Some("Stuck — the agent has stopped reporting anything at all"),
        "no_evidence" => Some("No signal from this agent yet"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DesktopHeader {
    pub id: String,
    pub title: String,
    pub slot: Option<i64>,
    pub current: bool,
    pub empty: bool,
    pub named: bool,
    pub home: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TileRow {
    pub desktop: String,
    pub id: String,
    pub kind: String,
    pub(crate) mark: Option<Mark>,
    pub title: String,
    pub selected: bool,
    pub tabs: Option<TabsUnder>,
    /// What is unread in a browser's only tab, once it is pinned.
    pub unread: Option<Unread>,
}

/// The tabs a browser tile's row holds under it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TabsUnder {
    Listed,
    /// Folded away: how many there are, and whether something is unread in one.
    Folded {
        count: usize,
        unread: bool,
    },
}

impl TabsUnder {
    fn of(
        leaf: &crate::desktop::layout::Leaf,
        folded: bool,
        unread_in: impl Fn(&StoredTab) -> Option<Unread>,
    ) -> Option<TabsUnder> {
        let (tabs, _) = listed_tabs(leaf);
        match (tabs.len(), folded) {
            (0, _) => None,
            (_, false) => Some(TabsUnder::Listed),
            (count, true) => Some(TabsUnder::Folded {
                count,
                unread: tabs.iter().any(|tab| unread_in(tab).is_some()),
            }),
        }
    }
}

impl TileRow {
    pub fn word(&self) -> &'static str {
        self.mark.map_or("TILE", Mark::word)
    }

    pub fn icon(&self) -> &'static rune::Icon {
        icon_of(self.mark)
    }
}

pub fn tile_icon(kind: &str, params: &str) -> &'static rune::Icon {
    icon_of(Mark::of(kind, params))
}

fn icon_of(mark: Option<Mark>) -> &'static rune::Icon {
    mark.map_or(&attn_ui::icon::NOTEBOOK, Mark::icon)
}

pub(crate) fn web_site(url: &str) -> String {
    url.split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(rest))
        .filter(|host| !host.is_empty())
        .unwrap_or(url)
        .to_owned()
}

/// The tabs a browser tile lists under its row, and the one it shows: none while it has only one.
fn listed_tabs(leaf: &crate::desktop::layout::Leaf) -> (&[StoredTab], usize) {
    match &leaf.kind {
        crate::desktop::layout::LeafKind::Tile {
            kind,
            tabs,
            tab_shown,
            ..
        } if kind == crate::browser::KIND && tabs.len() > 1 => (tabs, *tab_shown),
        _ => (&[], 0),
    }
}

/// The tab of a browser tile that holds only one, pinned.
fn only_pinned_tab(leaf: &crate::desktop::layout::Leaf) -> Option<&StoredTab> {
    match &leaf.kind {
        crate::desktop::layout::LeafKind::Tile { kind, tabs, .. }
            if kind == crate::browser::KIND && tabs.len() == 1 =>
        {
            tabs.first().filter(|tab| tab.pinned)
        }
        _ => None,
    }
}

fn tab_lines(
    desktop: &str,
    leaf: &crate::desktop::layout::Leaf,
    unread_in: impl Fn(&StoredTab) -> Option<Unread>,
) -> impl Iterator<Item = Line> {
    let (tabs, shown) = listed_tabs(leaf);
    tabs.iter().enumerate().map(move |(index, tab)| {
        Line::Tab(TabRow {
            desktop: desktop.to_owned(),
            tile: leaf.id.clone(),
            id: tab.id.clone(),
            index,
            title: if !tab.name.is_empty() {
                tab.name.clone()
            } else if tab.title.is_empty() {
                web_site(&tab.url)
            } else {
                tab.title.clone()
            },
            shown: index == shown,
            pinned: tab.pinned,
            unread: tab.pinned.then(|| unread_in(tab)).flatten(),
            last: index + 1 == tabs.len(),
        })
    })
}

pub(crate) fn tile_title_with_draft(
    kind: &str,
    params: &str,
    (modules, bots): (&crate::module::Modules, &[attn_protocol::Bot]),
    content: Option<&attn_protocol::DesktopTileContentMessage>,
    draft_title: Option<&str>,
    seeds: &[std::sync::Arc<attn_protocol::Seed>],
    garden: Option<&crate::garden::ProfileState>,
    artifacts: Option<&crate::AppStore>,
) -> String {
    match TileKind::parse(kind) {
        Some(TileKind::Seed) if !params.is_empty() => garden
            .and_then(|g| crate::garden::shown_seed(g, seeds, params))
            .or_else(|| {
                seeds
                    .iter()
                    .find(|s| s.id == params)
                    .map(std::sync::Arc::as_ref)
            })
            .map_or_else(|| params.to_owned(), |s| s.title.clone()),
        Some(TileKind::Seed) => "seed".into(),
        Some(TileKind::Browser) if !params.is_empty() => web_site(params),
        Some(TileKind::Machines) => "Machines".into(),
        Some(TileKind::Module) => crate::module::tile_title(modules, bots, params),
        Some(TileKind::Surface) => crate::surface::tile_title(params),
        Some(TileKind::Artifact) => crate::artifact::tile::title(artifacts, params),
        Some(TileKind::Notebook) => crate::notebook::Params::parse(params)
            .path
            .map_or_else(|| "Editor".into(), |path| basename(&path)),
        Some(TileKind::Markdown) => {
            let path = content
                .map(|c| c.path.clone())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| path_in(params));
            let readable = content
                .filter(|c| c.error.as_deref().is_none_or(str::is_empty))
                .map(|c| c.content.as_str());
            let drafted = || draft_title.map(str::to_owned);
            if crate::attndoc::is_attndoc_path(&path) {
                drafted().or_else(|| readable.and_then(attndoc_title))
            } else {
                readable.and_then(document_title).or_else(drafted)
            }
            .unwrap_or_else(|| basename_or(&path, kind))
        }
        Some(TileKind::Browser) | None => basename_or(params, kind),
    }
}

fn basename_or(path: &str, unnamed: &str) -> String {
    if path.is_empty() {
        unnamed.to_owned()
    } else {
        basename(path)
    }
}

pub fn document_tab(kind: &str, params: &str) -> String {
    let path = if kind == "markdown" {
        path_in(params)
    } else {
        params.to_owned()
    };
    Some(basename(&path))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| kind.to_owned())
}

fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_owned()
}

fn path_in(params: &str) -> String {
    serde_json::from_str::<Value>(params)
        .ok()
        .and_then(|v| v.get("path").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| params.to_owned())
}

/// The longest a document's title runs before it ends in an ellipsis.
const MAX_DOCUMENT_TITLE: usize = 80;

fn document_title(markdown: &str) -> Option<String> {
    let markdown = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    document_title_lines(markdown.split('\n'))
}

fn attndoc_title(raw: &str) -> Option<String> {
    match crate::attndoc::parse_tolerant(raw) {
        crate::attndoc::ParseOutcome::Parsed { doc, .. } => doc.title(),
        crate::attndoc::ParseOutcome::RawFallback { .. } => None,
    }
}

/// How far into a document its front matter may close when deriving a title (matches
/// `notebook::editor::markdown::FRONT_MATTER_SCAN`).
const FRONT_MATTER_SCAN: usize = 4096;

pub(crate) fn document_title_lines<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut iter = lines.peekable();
    let first = (*iter.peek()?)
        .strip_prefix('\u{feff}')
        .unwrap_or(iter.peek()?);
    let mut buffered: Vec<&'a str> = Vec::new();
    if first.trim() == "---" {
        let head = iter.next()?;
        let mut scanned = head.len() + 1;
        buffered.push(head);
        let mut closed = false;
        for line in iter.by_ref() {
            buffered.push(line);
            if line.trim() == "---" {
                closed = true;
                break;
            }
            scanned += line.len() + 1;
            if scanned >= FRONT_MATTER_SCAN {
                break;
            }
        }
        if closed {
            buffered.clear();
        }
    }
    buffered.into_iter().chain(iter).find_map(|line| {
        let raw = line.strip_prefix('\u{feff}').unwrap_or(line).trim();
        if raw.is_empty()
            || is_thematic_rule(raw)
            || (raw.starts_with("<!--") && raw.ends_with("-->"))
        {
            return None;
        }
        let title = plain_inline(heading_text(raw));
        if title.is_empty() {
            return None;
        }
        Some(if title.chars().count() > MAX_DOCUMENT_TITLE {
            let cut: String = title.chars().take(MAX_DOCUMENT_TITLE - 1).collect();
            format!("{}…", cut.trim_end())
        } else {
            title
        })
    })
}

fn is_thematic_rule(raw: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        match marker {
            None => marker = Some(ch),
            Some(m) if m != ch => return false,
            _ => {}
        }
        count += 1;
    }
    count >= 3
}

fn heading_text(line: &str) -> &str {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    let marked = (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace);
    let text = if marked {
        line[hashes..].trim_start()
    } else {
        line
    };
    let unclosed = text.trim_end_matches('#');
    if unclosed.ends_with(char::is_whitespace) {
        unclosed.trim_end()
    } else {
        text
    }
}

fn plain_inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let label_end = rest[open..].find(']').map(|i| open + i);
        let link = label_end.filter(|&e| rest[e + 1..].starts_with('('));
        let close = link.and_then(|e| rest[e + 1..].find(')').map(|i| e + 1 + i));
        match (label_end, close) {
            (Some(end), Some(close)) => {
                let before = &rest[..open];
                out.push_str(before.strip_suffix('!').unwrap_or(before));
                out.push_str(&rest[open + 1..end]);
                rest = &rest[close + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out.retain(|c| !matches!(c, '*' | '_' | '`' | '~'));
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TabRow {
    pub desktop: String,
    pub tile: String,
    pub id: String,
    pub index: usize,
    pub title: String,
    pub shown: bool,
    pub pinned: bool,
    /// What is unread in a pinned tab.
    pub unread: Option<Unread>,
    pub last: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Line {
    Desktop(DesktopHeader),
    Agent {
        desktop: String,
        leaf: String,
        row: Box<AgentRow>,
        /// How deep the row stands under the agent that started it, and the lines to it.
        stands: (u8, TreeLines),
    },
    Tile(TileRow),
    Tab(TabRow),
}

impl Line {
    pub fn desktop(&self) -> &str {
        match self {
            Line::Desktop(d) => &d.id,
            Line::Agent { desktop, .. } => desktop,
            Line::Tile(t) => &t.desktop,
            Line::Tab(t) => &t.desktop,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Line::Desktop(d) => format!("sidebar.desktop.{}", d.id),
            Line::Agent { row, .. } => format!("sidebar.session.{}", row.id),
            Line::Tile(t) => format!("sidebar.tile.{}.{}", t.desktop, t.id),
            Line::Tab(t) => format!("sidebar.tile.{}.{}.tab.{}", t.desktop, t.tile, t.id),
        }
    }
}

pub fn display_name(session: &Session, harnesses: &[Harness]) -> String {
    if !session.label.is_empty() {
        return session.label.clone();
    }
    match session.title.as_deref() {
        Some(title) if !title.is_empty() => title.to_owned(),
        _ => harness_label(harnesses, &session.agent),
    }
}

pub fn harness_label(harnesses: &[Harness], agent: &str) -> String {
    crate::harness::catalog::name(harnesses, agent)
}

pub fn ordered_desktops(desktops: &[Desktop]) -> Vec<&Desktop> {
    let mut ordered: Vec<&Desktop> = desktops.iter().collect();
    ordered.sort_by(|a, b| a.order_key.cmp(&b.order_key));
    ordered
}

pub fn sorted_desktop_ids(desktops: &[Desktop]) -> Vec<String> {
    let slot = |d: &Desktop| d.shortcut_slot.filter(|s| *s > 0);
    let mut sorted = ordered_desktops(desktops);
    sorted.sort_by(|a, b| match (slot(a), slot(b)) {
        _ if a.is_home() || b.is_home() => b.is_home().cmp(&a.is_home()),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => match (a.name.trim(), b.name.trim()) {
            ("", "") => std::cmp::Ordering::Equal,
            ("", _) => std::cmp::Ordering::Greater,
            (_, "") => std::cmp::Ordering::Less,
            (a, b) => natural(a, b),
        },
    });
    sorted.into_iter().map(|d| d.id.clone()).collect()
}

fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn runs(s: &str) -> Vec<(bool, String)> {
        let mut runs: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match runs.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => runs.push((digit, c.to_string())),
            }
        }
        runs
    }
    let key = |(digit, run): &(bool, String)| {
        if *digit {
            let value = run.trim_start_matches('0');
            (0, value.len(), value.to_owned())
        } else {
            (1, 0, run.to_lowercase())
        }
    };
    runs(a).iter().map(key).cmp(runs(b).iter().map(key))
}

pub fn desktop_number(desktop: &Desktop, desktops: &[Desktop]) -> i64 {
    if let Some(slot) = desktop.shortcut_slot.filter(|slot| *slot > 0) {
        return slot;
    }
    let extra = ordered_desktops(desktops)
        .into_iter()
        .filter(|d| d.shortcut_slot.unwrap_or(0) <= 0 && !d.is_home())
        .position(|d| d.id == desktop.id)
        .unwrap_or(0);
    SHORTCUT_SLOTS + extra as i64 + 1
}

pub fn desktop_title(desktop: &Desktop, desktops: &[Desktop]) -> String {
    let name = desktop.name.trim();
    if desktop.is_home() {
        "Home".to_owned()
    } else if name.is_empty() {
        format!("Desktop {}", desktop_number(desktop, desktops))
    } else {
        name.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AutomationRunLine {
    pub desktop: String,
    pub leaf: String,
    pub row: Box<AgentRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AutomationSection {
    pub active: Vec<AutomationRunLine>,
    pub finished: Vec<AutomationRunLine>,
    pub needing: usize,
}

/// Which desktops attn's sidebar lists: all but the home, a desktop of automation runs alone,
/// and an empty ephemeral or crew launch desktop the person is not on.
pub(crate) struct Listing<'a> {
    sessions: HashMap<&'a str, &'a Session>,
    crew_launch: HashSet<&'a str>,
}

impl<'a> Listing<'a> {
    pub(crate) fn of(facts: &'a Facts) -> Self {
        Listing {
            sessions: (facts.sessions.iter())
                .map(|s| (s.id.as_str(), s))
                .collect(),
            crew_launch: crew_launch_desktops(facts),
        }
    }

    pub(crate) fn lists(&self, desktop: &Desktop, current: bool) -> bool {
        !desktop.is_home()
            && !is_automation_desktop(desktop, &self.sessions)
            && (current
                || !(is_empty_ephemeral_desktop(desktop)
                    || is_empty_crew_launch_desktop(desktop, &self.crew_launch)))
    }
}

pub(crate) fn crew_launch_desktops(facts: &Facts) -> HashSet<&str> {
    let selected = &facts.profiles.selected;
    facts
        .crew
        .iter()
        .filter(|m| m.profile_id.as_str() == selected && !m.retired)
        .filter_map(|m| {
            m.launch_desktop
                .as_ref()?
                .desktop_id
                .as_deref()
                .filter(|id| !id.is_empty())
        })
        .collect()
}

pub(crate) fn is_empty_ephemeral_desktop(desktop: &Desktop) -> bool {
    desktop.ephemeral == Some(true)
        && desktop.shortcut_slot.unwrap_or(0) <= 0
        && desktop.panes.is_empty()
        && desktop.leaves().into_iter().all(|l| l.tile().is_none())
}

pub(crate) fn is_empty_crew_launch_desktop(
    desktop: &Desktop,
    crew_launch_desktops: &HashSet<&str>,
) -> bool {
    desktop.shortcut_slot.unwrap_or(0) <= 0
        && desktop.panes.is_empty()
        && desktop.leaves().into_iter().all(|l| l.tile().is_none())
        && crew_launch_desktops.contains(desktop.id.as_str())
}

pub(crate) fn is_automation_desktop(desktop: &Desktop, by_id: &HashMap<&str, &Session>) -> bool {
    if desktop.shortcut_slot.unwrap_or(0) > 0 || desktop.panes.is_empty() {
        return false;
    }
    if !desktop.leaves().into_iter().all(|l| l.tile().is_none()) {
        return false;
    }
    let session = |id: &str| by_id.get(id).copied();
    let queued = |id: &str| session(id).is_some_and(super::queue::in_automations_queue);
    let shell_of_queued = |s: &Session| {
        s.parent_session_id
            .as_ref()
            .map(SessionID::as_str)
            .is_some_and(queued)
    };
    desktop.panes.iter().any(|p| queued(&p.session_id))
        && desktop.panes.iter().all(|p| {
            session(&p.session_id)
                .is_some_and(|s| super::queue::in_automations_queue(s) || shell_of_queued(s))
        })
}

pub fn desktop_lines(
    facts: &Facts,
    garden: Option<&crate::garden::ProfileState>,
    notebook: Option<&crate::notebook::Notebook>,
    artifacts: Option<&crate::AppStore>,
    on_screen: &[SessionID],
    crew_entries: &[super::crew::DesktopEntry],
    folds: &TabFolds,
) -> Vec<Line> {
    let desktops = &facts.desktops;
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let desktop_of: HashMap<&str, &str> = desktops
        .iter()
        .flat_map(|d| {
            d.panes
                .iter()
                .map(|p| (p.session_id.as_str(), d.id.as_str()))
        })
        .collect();
    let mut agents_on: HashMap<&str, Vec<&Session>> = HashMap::new();
    for session in facts.sessions.iter() {
        if let Some(desktop) = desktop_of.get(session.id.as_str()) {
            agents_on.entry(desktop).or_default().push(session);
        }
    }
    let crew_sessions: HashSet<&str> = crew_entries
        .iter()
        .filter_map(super::crew::DesktopEntry::active_session)
        .collect();
    let crew_launch_desktops = crew_launch_desktops(facts);
    let open_asks = OpenAsks::of(facts);
    let dispatchers = Dispatchers::of(facts);
    let live = artifacts.map(unread::marks).unwrap_or_default();
    let mut lines = Vec::new();
    for desktop in ordered_desktops(desktops) {
        if is_automation_desktop(desktop, &by_id) {
            continue;
        }
        let shown = current == Some(desktop.id.as_str());
        if !shown && is_empty_ephemeral_desktop(desktop) {
            continue;
        }
        let unslotted = desktop.shortcut_slot.unwrap_or(0) <= 0;
        let crew_only_panes = unslotted
            && !desktop.panes.is_empty()
            && desktop.leaves().into_iter().all(|l| l.tile().is_none())
            && desktop
                .panes
                .iter()
                .all(|p| crew_sessions.contains(p.session_id.as_str()));
        let crew_own_desktop =
            unslotted && (crew_launch_desktops.contains(desktop.id.as_str()) || crew_only_panes);
        let active_session = desktop
            .panes
            .iter()
            .find(|p| p.pane_id == desktop.active_pane_id)
            .map(|p| p.session_id.as_str());
        let session_of: HashMap<&str, &str> = desktop
            .panes
            .iter()
            .filter(|p| !p.session_id.is_empty())
            .map(|p| (p.pane_id.as_str(), p.session_id.as_str()))
            .collect();
        let mut children = Vec::new();
        let mut placed = HashSet::new();
        let mut suppressed_crew = false;
        for leaf in desktop.leaves() {
            match leaf.tile() {
                Some((kind, params)) => {
                    let folded = folds.has(&desktop.id, &leaf.id);
                    let page = TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    };
                    let unread_in = |tab: &StoredTab| unread::in_stored_tab(&live, &page, tab);
                    children.push(Line::Tile(TileRow {
                        desktop: desktop.id.clone(),
                        mark: Mark::of(kind, params),
                        title: tile_title_with_draft(
                            kind,
                            params,
                            (&facts.modules, &facts.bots),
                            facts.tile_contents.get(&page).map(|c| &*c.message),
                            notebook.and_then(|n| n.tile_document_title(&leaf.id)),
                            facts.garden.of(&facts.profiles.selected),
                            garden,
                            artifacts,
                        ),
                        selected: shown && leaf.id == desktop.active_pane_id,
                        id: leaf.id.clone(),
                        kind: kind.to_owned(),
                        tabs: TabsUnder::of(leaf, folded, unread_in),
                        unread: only_pinned_tab(leaf).and_then(unread_in),
                    }));
                    if !folded {
                        children.extend(tab_lines(&desktop.id, leaf, unread_in));
                    }
                }
                None => {
                    let Some(session) = session_of
                        .get(leaf.id.as_str())
                        .and_then(|id| by_id.get(id))
                    else {
                        continue;
                    };
                    if super::bots::runs_as_a_bot(facts, session) {
                        placed.insert(session.id.as_str());
                        continue;
                    }
                    if crew_own_desktop && crew_sessions.contains(session.id.as_str()) {
                        suppressed_crew = true;
                        placed.insert(session.id.as_str());
                        continue;
                    }
                    if placed.insert(session.id.as_str()) {
                        children.push(agent_line(
                            facts,
                            &open_asks,
                            &dispatchers,
                            desktop,
                            &leaf.id,
                            session,
                            shown,
                            active_session,
                            on_screen,
                        ));
                    }
                }
            }
        }
        for &session in agents_on.get(desktop.id.as_str()).into_iter().flatten() {
            if let Some(pane) = desktop
                .panes
                .iter()
                .find(|p| p.session_id == session.id.as_str())
                && placed.insert(session.id.as_str())
            {
                if super::bots::runs_as_a_bot(facts, session) {
                    continue;
                }
                if crew_own_desktop && crew_sessions.contains(session.id.as_str()) {
                    suppressed_crew = true;
                    continue;
                }
                children.push(agent_line(
                    facts,
                    &open_asks,
                    &dispatchers,
                    desktop,
                    &pane.pane_id,
                    session,
                    shown,
                    active_session,
                    on_screen,
                ));
            }
        }
        if super::queue::one_picker(facts) {
            set_under_starters(&mut children, &by_id);
        }
        if crew_own_desktop && children.is_empty() && (suppressed_crew || !shown) {
            continue;
        }
        lines.push(Line::Desktop(DesktopHeader {
            id: desktop.id.clone(),
            title: desktop_title(desktop, desktops),
            slot: desktop.shortcut_slot.filter(|slot| *slot > 0),
            current: shown,
            empty: children.is_empty(),
            named: !desktop.name.trim().is_empty(),
            home: desktop.is_home(),
        }));
        lines.extend(children);
    }
    lines
}

fn agent_row_for(
    facts: &Facts,
    open_asks: &OpenAsks,
    dispatchers: &Dispatchers,
    session: &Session,
    shown: bool,
    active: Option<&str>,
    on_screen: &[SessionID],
) -> AgentRow {
    let selected = shown && active == Some(session.id.as_str());
    let mut row = AgentRow::of(session, facts, selected)
        .asking(open_asks, session)
        .chained(dispatchers, session);
    row.settle_run = row.owed && !row.offline && super::queue::in_automations_queue(session);
    if on_screen.contains(&session.id) {
        row
    } else {
        row.off_screen(session)
    }
}

fn agent_line(
    facts: &Facts,
    open_asks: &OpenAsks,
    dispatchers: &Dispatchers,
    desktop: &Desktop,
    leaf: &str,
    session: &Session,
    shown: bool,
    active: Option<&str>,
    on_screen: &[SessionID],
) -> Line {
    Line::Agent {
        desktop: desktop.id.clone(),
        leaf: leaf.to_owned(),
        row: Box::new(agent_row_for(
            facts,
            open_asks,
            dispatchers,
            session,
            shown,
            active,
            on_screen,
        )),
        stands: Default::default(),
    }
}

/// Sets each agent of one desktop's `lines` under the one that started it, where that one or
/// others it started stand right above. The lines keep their order.
fn set_under_starters(lines: &mut [Line], sessions: &HashMap<&str, &Session>) {
    let mut depths = Vec::with_capacity(lines.len());
    let mut above: Vec<&str> = Vec::new();
    for line in lines.iter() {
        let Line::Agent { row, .. } = line else {
            above.clear();
            depths.push(0);
            continue;
        };
        let session = sessions.get(row.id.as_str());
        let starter = session.and_then(|s| s.dispatcher_session_id.as_ref());
        let under = starter.and_then(|id| above.iter().rposition(|above| *above == id.as_str()));
        above.truncate(under.map_or(0, |at| at + 1));
        depths.push(above.len().min(super::family::levels()));
        above.extend(session.map(|s| s.id.as_str()));
    }
    for (i, line) in lines.iter_mut().enumerate() {
        if let Line::Agent { stands, .. } = line {
            *stands = (depths[i] as u8, TreeLines::among(&depths, i));
        }
    }
}

pub fn desktop_automations(
    facts: &Facts,
    on_screen: &[SessionID],
    now_ms: i64,
) -> AutomationSection {
    let desktops = &facts.desktops;
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let open_asks = OpenAsks::of(facts);
    let dispatchers = Dispatchers::of(facts);
    let mut active: Vec<(u8, Option<&str>, usize, AutomationRunLine)> = Vec::new();
    let mut finished: Vec<(&str, AutomationRunLine)> = Vec::new();
    let mut needing = 0usize;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut order = 0usize;

    for desktop in ordered_desktops(desktops) {
        if !is_automation_desktop(desktop, &by_id) {
            continue;
        }
        let shown = current == Some(desktop.id.as_str());
        let active_session = desktop
            .panes
            .iter()
            .find(|p| p.pane_id == desktop.active_pane_id)
            .map(|p| p.session_id.as_str());
        let session_of: HashMap<&str, &str> = desktop
            .panes
            .iter()
            .filter(|p| !p.session_id.is_empty())
            .map(|p| (p.pane_id.as_str(), p.session_id.as_str()))
            .collect();
        let ordered_leaves: Vec<(String, &Session)> = desktop
            .leaves()
            .into_iter()
            .filter(|l| l.tile().is_none())
            .filter_map(|l| {
                let session = session_of
                    .get(l.id.as_str())
                    .and_then(|id| by_id.get(id))
                    .copied()?;
                Some((l.id.clone(), session))
            })
            .chain(desktop.panes.iter().filter_map(|p| {
                let session = by_id.get(p.session_id.as_str()).copied()?;
                Some((p.pane_id.clone(), session))
            }))
            .collect();
        for (leaf_id, session) in ordered_leaves {
            if !seen.insert(session.id.as_str()) {
                continue;
            }
            let row = agent_row_for(
                facts,
                &open_asks,
                &dispatchers,
                session,
                shown,
                active_session,
                on_screen,
            );
            let needs = crate::automations::runs::needs_you(session, facts, now_ms);
            if needs {
                needing += 1;
            }
            let snoozed = super::queue::is_snoozed(session.turn_snoozed_until.as_deref(), now_ms);
            let wants_attention = needs || (!snoozed && row.asks > 0);
            let live = session.agent == "shell"
                || matches!(
                    row.state,
                    AgentState::Launching
                        | AgentState::Working
                        | AgentState::Scheduled
                        | AgentState::Recoverable
                );
            let keep_offline_row = row.offline && row.owed;
            let run = AutomationRunLine {
                desktop: desktop.id.clone(),
                leaf: leaf_id,
                row: Box::new(row),
            };
            if wants_attention {
                active.push((0, session.turn_opened_at.as_deref(), order, run));
            } else if live || keep_offline_row {
                active.push((1, None, order, run));
            } else if run.row.selected || on_screen.contains(&session.id) {
                active.push((2, None, order, run));
            } else {
                finished.push((session.state_since.as_str(), run));
            }
            order += 1;
        }
    }

    active.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.is_none().cmp(&b.1.is_none()))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    finished.sort_by(|a, b| b.0.cmp(a.0).then_with(|| a.1.row.id.cmp(&b.1.row.id)));

    AutomationSection {
        active: active.into_iter().map(|(_, _, _, run)| run).collect(),
        finished: finished.into_iter().map(|(_, run)| run).collect(),
        needing,
    }
}
