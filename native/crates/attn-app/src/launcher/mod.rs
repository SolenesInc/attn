mod address;
pub(crate) mod note;
pub(crate) mod routed;
mod view;

use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResultMessage, BrowseDirectoryMessage,
    BrowseDirectoryResultMessage, DeleteWorktreeMessage, DeleteWorktreeResultMessage,
    DirectoryEntry, GetRecentLocationsMessage, GetRepoInfoMessage, GetRepoInfoResultMessage,
    Harness, InspectPathMessage, InspectPathResultMessage, LaunchChoices, LaunchWorktree,
    OutpostInfo, PathInspection, RecentLocation, RecentLocationsResultMessage, RepoInfo,
};
use rune::{Chord, Key, KeyEvent, KeyPlatform, TextEdit, Tx};

use crate::State;
use crate::folders::FolderFor;
use crate::machine::Machines;
use crate::picker::{
    Agents, Choice, Direction, Lists, Memory, Offer, Spawn, TERMINAL, Which, agent_key, agents,
    close, paths, remember, remembered, spawn_then, worktree_name,
};
pub(crate) use address::{
    Address, Machine, address_of, home, machine_for, machine_prefix, named_address, parse,
};
use routed::{PlaceRow, Places, Reading};
pub(crate) use view::{age, age_column, framed, machine_tag, quiet};

/// Whether the user put the launcher's tips away: `dismissed`, or empty once `?` or the
/// palette brought them back.
pub(crate) const TIPS_PREF: &str = "attn.launcher.tips_dismissed";
const TIPS_DISMISSED: &str = "dismissed";
/// How often the launcher redraws while it waits on an outpost's listing, so the time it has
/// waited counts up.
const ASKING_TICK: f64 = 0.1;
/// How often the launcher redraws while a start on an outpost is under way, so a stall's
/// seconds count up.
const STARTING_TICK: f64 = 1.0;

pub(crate) struct Launcher {
    pub(crate) which: Which,
    pub(crate) choosing: Option<Chooser>,
    pub(crate) opening: u64,
    pub(crate) desktop: Option<String>,
    anchor: Option<String>,
    direction: Direction,
    pub(crate) choice: Choice,
    pub(crate) note: Option<note::Note>,
    pub(crate) query: TextEdit,
    fresh: bool,
    highlight: Option<RowId>,
    pub(crate) drawn: Drawn,
    kept: Option<(usize, [f32; 4])>,
    listings: BTreeMap<String, Listing>,
    inspections: BTreeMap<String, Inspection>,
    arrivals: u64,
    homes: BTreeMap<String, String>,
    catalogs: BTreeMap<String, Option<Vec<Harness>>>,
    pub(crate) place: Option<Where>,
    repositories: Reading,
    repositories_asked: u64,
    pub(crate) places: Option<Places>,
    pub(crate) problem: Option<Problem>,
    pub(crate) busy: Option<Busy>,
    generation: u64,
    names: BTreeMap<String, String>,
    replaces: Option<String>,
    pub(crate) now_ms: i64,
    enter_waits: Option<(String, bool)>,
}

pub(crate) struct Where {
    pub(crate) repo: String,
    pub(crate) host: Option<String>,
    pub(crate) info: Option<RepoInfo>,
    pub(crate) branch: TextEdit,
    highlight: Option<WhereRow>,
    from: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WhereRow {
    New {
        current: bool,
        branch: String,
    },
    Main {
        branch: String,
    },
    Existing {
        path: String,
        branch: String,
        created_at: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Showing {
    Locations,
    Places,
    Where,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Problem {
    pub(crate) message: String,
    pub(crate) reason: Option<String>,
}

impl From<String> for Problem {
    fn from(message: String) -> Problem {
        Problem {
            message,
            reason: None,
        }
    }
}

pub(crate) struct Starting {
    pub(crate) host: Option<String>,
    pub(crate) at_ms: i64,
}

/// What the launcher is waiting on the daemon to finish, on which machine and since when.
pub(crate) enum Busy {
    Starting(Starting),
    Deleting {
        host: Option<String>,
        path: String,
        at_ms: i64,
    },
}

impl Busy {
    pub(crate) fn host(&self) -> Option<&str> {
        match self {
            Busy::Starting(starting) => starting.host.as_deref(),
            Busy::Deleting { host, .. } => host.as_deref(),
        }
    }

    pub(crate) fn at_ms(&self) -> i64 {
        match self {
            Busy::Starting(starting) => starting.at_ms,
            Busy::Deleting { at_ms, .. } => *at_ms,
        }
    }
}

pub(crate) enum Listing {
    Pending {
        started_ms: i64,
    },
    Listed {
        directory: String,
        entries: Vec<DirectoryEntry>,
        at_ms: i64,
        order: u64,
    },
    Missing,
    Failed(String),
    Refused(String),
}

pub(crate) enum Inspection {
    Pending,
    Inspected {
        inspection: PathInspection,
        order: u64,
    },
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Recent,
    Folder,
    Machine,
    Elsewhere,
    Repository,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) kind: Kind,
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) host: Option<String>,
    pub(crate) repo_root: Option<String>,
    pub(crate) last_seen: Option<String>,
    pub(crate) identity: Option<String>,
}

pub(crate) struct Drawn {
    pub(crate) list: rune::Live<[f32; 4]>,
    pub(crate) row: rune::Live<[f32; 4]>,
}

impl Drawn {
    fn new() -> Self {
        Drawn {
            list: rune::Live::new([0.0; 4]),
            row: rune::Live::new([0.0; 4]),
        }
    }

    fn showed_row_whole(&self) -> bool {
        let ([_, top, _, height], [_, list_top, _, list_height]) =
            (self.row.get(), self.list.get());
        height > 0.0 && top >= list_top - 0.5 && top + height <= list_top + list_height + 0.5
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowId {
    kind: Kind,
    host: Option<String>,
    path: String,
}

impl Row {
    fn id(&self) -> RowId {
        RowId {
            kind: self.kind,
            host: self.host.clone(),
            path: self.path.clone(),
        }
    }
}

pub(crate) fn split_browse(path: &str) -> (String, String) {
    match path.rfind('/') {
        None => ("~".into(), path.get(1..).unwrap_or_default().into()),
        Some(0) => ("/".into(), path[1..].into()),
        Some(slash) => (path[..slash].into(), path[slash + 1..].into()),
    }
}

fn matching_folders<'a>(entries: &'a [DirectoryEntry], fragment: &str) -> Vec<&'a DirectoryEntry> {
    let needle = fragment.to_lowercase();
    let (starts, rest): (Vec<_>, Vec<_>) = entries
        .iter()
        .filter(|e| e.is_dir && e.name.to_lowercase().contains(&needle))
        .partition(|e| e.name.to_lowercase().starts_with(&needle));
    starts.into_iter().chain(rest).collect()
}

pub(crate) fn outposts(state: &State) -> &[OutpostInfo] {
    &state.facts.outposts
}

pub(crate) fn outpost<'a>(outposts: &'a [OutpostInfo], host: &str) -> Option<&'a OutpostInfo> {
    outposts.iter().find(|o| o.id == host)
}

pub(crate) fn offered<'a>(state: &'a State, outposts: &'a [OutpostInfo]) -> Machines<'a> {
    Machines {
        outposts,
        app: &state.facts.machine,
        home_name: &state.facts.home_name,
    }
}

pub(crate) fn machine_name(machines: &Machines, host: Option<&str>) -> String {
    machines.name(host)
}

pub(crate) fn machine_of(machines: &Machines, host: Option<&str>) -> Machine {
    let outposts = machines.outposts;
    match host {
        None => home(machines),
        Some(host) => outpost(outposts, host).map_or_else(
            || Machine {
                host: Some(host.to_owned()),
                name: host.to_owned(),
                label: host.to_owned(),
            },
            |o| machine_for(o, machines),
        ),
    }
}

pub(crate) fn reachable(outposts: &[OutpostInfo], host: Option<&str>) -> bool {
    host.is_none_or(|host| outpost(outposts, host).is_some_and(|o| o.reach == "reachable"))
}

fn unreachable_reason(outpost: Option<&OutpostInfo>, now_ms: i64) -> String {
    let Some(outpost) = outpost else {
        return format!(
            "It is no longer attached to {}.",
            crate::machine::this_machine()
        );
    };
    match outpost.state.as_str() {
        "refused" => outpost
            .last_error
            .clone()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "It refused the connection.".into()),
        "lost" => match view::age(&outpost.state_since, now_ms).as_str() {
            "now" | "" => "Lost just now.".into(),
            age => format!("Lost for {age}."),
        },
        _ => "Still connecting.".into(),
    }
}

fn key_on(host: Option<&str>, path: &str) -> String {
    format!("{}\n{path}", host.unwrap_or_default())
}

fn host_of(r: &RecentLocation) -> Option<String> {
    r.host.clone().filter(|h| !h.is_empty())
}

pub(crate) struct Chooser {
    pub(crate) purpose: FolderFor,
}

pub(crate) fn choose_folder(
    state: &mut State,
    purpose: FolderFor,
    start: Option<String>,
    tx: &mut Tx,
) {
    let mut launcher = Launcher::open(Which::Dialog, None, None, Direction::Vertical, None, state);
    launcher.choosing = Some(Chooser { purpose });
    crate::picker::show_launcher(state, launcher, tx);
    let start = start.map_or_else(
        || "~/".to_owned(),
        |s| format!("{}/", s.trim_end_matches('/')),
    );
    set_query(state, Which::Dialog, start, tx);
}

pub(crate) fn change(state: &mut State, session: &str, tx: &mut Tx) {
    let Some(failed) = state.facts.sessions.iter().find(|s| s.id == session) else {
        return;
    };
    let Some(launch) = &failed.launch else {
        return;
    };
    let (desktop, anchor) = state
        .facts
        .desktops
        .iter()
        .find_map(|d| {
            let pane = d.panes.iter().find(|p| p.session_id == session)?;
            Some((d.id.clone(), pane.pane_id.clone()))
        })
        .unzip();
    let host = failed.host.clone();
    let folder = launch
        .cwd
        .clone()
        .unwrap_or_else(|| failed.directory.clone());
    let agent = if failed.kind == crate::harness::catalog::CHAT_KIND
        && crate::picker::kind_of(state, &failed.agent) != Some(crate::harness::catalog::CHAT_KIND)
    {
        crate::picker::CHAT.to_owned()
    } else {
        failed.agent.to_string()
    };
    let worktree = launch
        .worktree
        .clone()
        .filter(|w| w.existing != Some(true) && w.clone_url.is_none());
    let mut launcher = Launcher::open(
        Which::Dialog,
        desktop,
        anchor,
        Direction::Vertical,
        Some(&agent),
        state,
    );
    launcher.replaces = Some(session.to_owned());
    crate::picker::show_launcher(state, launcher, tx);
    let machine = machine_of(&offered(state, outposts(state)), host.as_deref());
    set_query(state, Which::Dialog, address_of(&machine, &folder), tx);
    if let Some(worktree) = worktree {
        open_where_for(
            state,
            Which::Dialog,
            folder,
            host,
            worktree.branch,
            worktree.starting_from,
            tx,
        );
    }
}

fn choose(state: &mut State, which: Which, row: Option<Row>, tx: &mut Tx) {
    if state
        .window
        .launching
        .launcher(which)
        .is_none_or(|l| l.choosing.is_none())
    {
        return;
    }
    let row = row.or_else(|| {
        let launcher = state.window.launching.launcher(which)?;
        launcher.rows(state).into_iter().next()
    });
    let Some(row) = row else {
        let name = machine_name(&offered(state, outposts(state)), None);
        if let Some(launcher) = state.window.launching.launcher_mut(which) {
            launcher.problem = Some(format!("Choose a folder on {name}").into());
        }
        return;
    };
    crate::picker::close_with(state, Some(row.path), tx);
}

impl Launcher {
    pub(crate) fn open(
        which: Which,
        desktop: Option<String>,
        anchor: Option<String>,
        direction: Direction,
        agent: Option<&str>,
        state: &State,
    ) -> Launcher {
        let desktop = desktop.or_else(|| state.facts.current_desktop().map(|d| d.id.clone()));
        Launcher {
            which,
            choosing: None,
            opening: state.window.launching.openings() + 1,
            desktop,
            anchor,
            direction,
            choice: Choice::new(agent, &state.facts.settings),
            note: None,
            query: TextEdit::default(),
            fresh: false,
            highlight: None,
            drawn: Drawn::new(),
            kept: None,
            listings: BTreeMap::new(),
            inspections: BTreeMap::new(),
            arrivals: 0,
            homes: BTreeMap::new(),
            catalogs: BTreeMap::new(),
            place: None,
            repositories: Reading::Off,
            repositories_asked: 0,
            enter_waits: None,
            places: None,
            problem: None,
            busy: None,
            generation: 0,
            names: BTreeMap::new(),
            replaces: None,
            now_ms: 0,
        }
    }

    pub(crate) fn field_key(&self) -> String {
        format!("{}.path.field", self.which.key())
    }

    pub(crate) fn showing(&self) -> Showing {
        match (&self.place, &self.places) {
            (Some(_), _) => Showing::Where,
            (None, Some(_)) => Showing::Places,
            (None, None) => Showing::Locations,
        }
    }

    pub(crate) fn list_key(&self) -> String {
        let w = self.which.key();
        match self.showing() {
            Showing::Where => format!("{w}.where"),
            Showing::Places => format!("{w}.places"),
            Showing::Locations => format!("{w}.locations"),
        }
    }

    pub(crate) fn field(&self) -> &TextEdit {
        match (&self.place, &self.places) {
            (Some(place), _) => &place.branch,
            (None, Some(places)) => &places.filter,
            (None, None) => &self.query,
        }
    }

    pub(crate) fn address(&self, state: &State) -> Address {
        parse(&self.query.text, &offered(state, outposts(state)))
    }

    pub(crate) fn home(&self, state: &State, host: Option<&str>) -> String {
        match host {
            None => state.window.launching.home.clone(),
            Some(host) => self.homes.get(host).cloned().unwrap_or_default(),
        }
    }

    pub(crate) fn display(&self, state: &State, path: &str, host: Option<&str>) -> String {
        paths::display(path, &self.home(state, host))
    }

    fn listing_keys(&self, state: &State, host: Option<&str>, dir: &str) -> [String; 2] {
        let home = self.home(state, host);
        [
            key_on(host, &paths::normalize(dir, &home)),
            key_on(host, &paths::normalize(dir, "")),
        ]
    }

    pub(crate) fn listing(&self, state: &State, host: Option<&str>, dir: &str) -> Option<&Listing> {
        let [known, asked] = self.listing_keys(state, host, dir);
        self.listings
            .get(&known)
            .or_else(|| self.listings.get(&asked))
    }

    pub(crate) fn known_repo(&self, state: &State, host: Option<&str>, path: &str) -> Option<bool> {
        let target = paths::normalize(path, &self.home(state, host));
        let parent = match target.rfind('/') {
            Some(0) | None => "/",
            Some(slash) => &target[..slash],
        };
        match self.listing(state, host, parent)? {
            Listing::Listed { entries, .. } => entries
                .iter()
                .find(|e| e.path == target)
                .map(|e| e.is_repo == Some(true)),
            _ => None,
        }
    }

    fn asked_path(&self, state: &State, item: &RecentLocation) -> String {
        let home = self.home(state, item.host.as_deref());
        if home.is_empty() {
            item.path.clone()
        } else {
            paths::display(&item.path, &home)
        }
    }

    fn forget_unanswered(&mut self, host: &str) {
        let on_host = key_on(Some(host), "");
        self.catalogs
            .retain(|h, catalog| h != host || catalog.is_some());
        self.listings.retain(|key, listing| {
            !key.starts_with(&on_host)
                || matches!(listing, Listing::Listed { .. } | Listing::Missing)
        });
        self.inspections.retain(|key, inspection| {
            !key.starts_with(&on_host) || matches!(inspection, Inspection::Inspected { .. })
        });
    }

    fn folders(&self, state: &State) -> Vec<Row> {
        let Address::Browse { path, machine, .. } = self.address(state) else {
            return Vec::new();
        };
        if machine.host.is_some() {
            return Vec::new();
        }
        let (dir, fragment) = split_browse(&path);
        let Some(Listing::Listed {
            directory, entries, ..
        }) = self.listing(state, None, &dir)
        else {
            return Vec::new();
        };
        let folder = |path: &str, name: String| Row {
            kind: Kind::Folder,
            path: path.to_owned(),
            name,
            host: None,
            repo_root: None,
            last_seen: None,
            identity: None,
        };
        let here = fragment.is_empty().then(|| {
            let shown = self.display(state, directory, None);
            folder(directory, format!("Choose {}", shown.trim_end_matches('/')))
        });
        here.into_iter()
            .chain(
                matching_folders(entries, &fragment)
                    .into_iter()
                    .map(|e| folder(&e.path, e.name.clone())),
            )
            .collect()
    }

    pub(crate) fn agents(&self, state: &State) -> Agents {
        let lists = Lists::in_force(state);
        let elsewhere = (self.catalogs.values().flatten())
            .flat_map(|harnesses| lists.installed(harnesses))
            .map(|h| h.id.clone());
        Agents::from_catalog(&state.facts.harnesses, lists)
            .with_installed(elsewhere)
            .only_listed()
    }

    pub(crate) fn agent(&self, state: &State) -> String {
        self.choice.agent_among(&self.agents(state))
    }

    fn installed_on(&self, state: &State, host: Option<&str>) -> Option<BTreeSet<String>> {
        let lists = Lists::in_force(state);
        match host {
            Some(host) => {
                let harnesses = self.catalogs.get(host)?.as_ref()?;
                Some(lists.installed(harnesses).map(|h| h.id.clone()).collect())
            }
            None => self
                .catalogs
                .values()
                .any(Option::is_some)
                .then(|| Agents::from_catalog(&state.facts.harnesses, lists).installed()),
        }
    }

    pub(crate) fn target(&self, state: &State) -> Option<String> {
        if let Some(place) = &self.place {
            return place.host.clone();
        }
        if self.places.is_some() {
            return self
                .place_highlighted(state)
                .and_then(|r| r.spot().and_then(|s| s.host.clone()));
        }
        let rows = self.rows(state);
        if let Some(row) = self.selected(&rows).and_then(|i| rows.get(i)) {
            return row.host.clone();
        }
        match self.address(state) {
            Address::Browse { machine, .. } => machine.host,
            Address::Search { machine, .. } => machine.and_then(|m| m.host),
            Address::Ambiguous { .. } => None,
        }
    }

    fn routes(&self, state: &State) -> bool {
        if self.place.is_some() {
            return false;
        }
        if let Some(places) = &self.places {
            return places.machine.is_none()
                && self.place_highlighted(state) == Some(PlaceRow::Auto);
        }
        let rows = self.rows(state);
        let Some(row) = self.selected(&rows).and_then(|i| rows.get(i)) else {
            return false;
        };
        row.kind == Kind::Repository
            && row.identity.is_some()
            && !matches!(
                self.address(state),
                Address::Search {
                    machine: Some(_),
                    ..
                }
            )
    }

    pub(crate) fn offer(&self, state: &State) -> Offer {
        let agents = self.agents(state);
        let target = self.target(state);
        let missing = self
            .installed_on(state, target.as_deref())
            .filter(|_| !self.routes(state))
            .map(|installed| {
                let lacking = agents
                    .ids()
                    .filter(|id| !Agents::everywhere(id) && !installed.contains(*id))
                    .cloned()
                    .collect();
                (
                    machine_name(&offered(state, outposts(state)), target.as_deref()),
                    lacking,
                )
            });
        Offer {
            agents,
            missing,
            outpost: target.is_some(),
        }
    }

    fn refusal(&self, state: &State, host: Option<&str>, agent: &str) -> Option<Problem> {
        let outposts = outposts(state);
        let name = machine_name(&offered(state, outposts), host);
        if let Some(host) = host
            && !reachable(outposts, Some(host))
        {
            return Some(Problem {
                message: format!("{name} is unreachable; this needs it now"),
                reason: Some(unreachable_reason(
                    outpost(outposts, host),
                    state.window.now_ms,
                )),
            });
        }
        let installed = self.installed_on(state, host)?;
        (!Agents::everywhere(agent) && !installed.contains(agent)).then(|| {
            let keys = if attn_ui::platform() == KeyPlatform::Mac {
                "⌥1–⌥9"
            } else {
                "Alt+1–Alt+9"
            };
            Problem::from(format!(
                "{} is not installed on {name}. Pick another harness ({keys}) or machine.",
                agents::named(&state.facts.harnesses, agent)
            ))
        })
    }

    pub(crate) fn rows(&self, state: &State) -> Vec<Row> {
        if self.choosing.is_some() {
            return self.folders(state);
        }
        let outposts = outposts(state);
        let mut recents: Vec<&RecentLocation> = state.window.launching.recents.iter().collect();
        recents.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
        let recent_row = |r: &RecentLocation| Row {
            kind: Kind::Recent,
            path: r.path.clone(),
            name: paths::basename(&r.path).to_owned(),
            host: host_of(r),
            repo_root: r.repo_root.clone().filter(|root| !root.is_empty()),
            last_seen: Some(r.last_seen.clone()),
            identity: None,
        };
        if self.routed()
            && let Address::Search { text, machine } = self.address(state)
        {
            let named = match &machine {
                Some(_) => Vec::new(),
                None => address::machines_named(&text, outposts),
            };
            return named
                .into_iter()
                .map(|o| Row {
                    kind: Kind::Machine,
                    path: "~/".into(),
                    name: format!("{}:", o.name),
                    host: Some(o.id.clone()),
                    repo_root: None,
                    last_seen: None,
                    identity: None,
                })
                .chain(routed::rows(self, state, &text, machine.as_ref()))
                .collect();
        }
        match self.address(state) {
            Address::Browse { path, machine, .. } => {
                let host = machine.host.as_deref();
                let needle = paths::expand(&path, &self.home(state, host)).to_lowercase();
                let bare = needle.trim_end_matches('/').to_owned();
                let (dir, fragment) = split_browse(&path);
                let mut rows: Vec<Row> = recents
                    .iter()
                    .filter(|r| {
                        let lower = r.path.to_lowercase();
                        host_of(r).as_deref() == host
                            && lower.starts_with(&needle)
                            && lower.trim_end_matches('/') != bare
                    })
                    .map(|r| recent_row(r))
                    .collect();
                let listed = self.listing(state, host, &dir);
                if let Some(Listing::Listed { entries, .. }) = listed {
                    rows.extend(
                        matching_folders(entries, &fragment)
                            .into_iter()
                            .map(|e| Row {
                                kind: Kind::Folder,
                                path: e.path.clone(),
                                name: e.name.clone(),
                                host: host.map(str::to_owned),
                                repo_root: (e.is_repo == Some(true)).then(|| e.path.clone()),
                                last_seen: None,
                                identity: None,
                            }),
                    );
                }
                if !outposts.is_empty() && matches!(listed, Some(Listing::Missing)) {
                    let mut elsewhere: Vec<(u64, Option<String>)> = std::iter::once(None)
                        .chain(outposts.iter().map(|o| Some(o.id.clone())))
                        .filter(|h| h.as_deref() != host && reachable(outposts, h.as_deref()))
                        .filter_map(|h| match self.listing(state, h.as_deref(), &dir) {
                            Some(Listing::Listed { order, .. }) => Some((*order, h)),
                            _ => None,
                        })
                        .collect();
                    elsewhere.sort_by_key(|(order, _)| *order);
                    rows.extend(elsewhere.into_iter().map(|(_, h)| Row {
                        kind: Kind::Elsewhere,
                        path: dir.clone(),
                        name: format!(
                            "{dir}/ is on {}",
                            machine_name(&offered(state, outposts), h.as_deref())
                        ),
                        host: h,
                        repo_root: None,
                        last_seen: None,
                        identity: None,
                    }));
                }
                rows
            }
            Address::Search {
                text,
                machine: Some(machine),
                ..
            } => {
                let host = machine.host;
                let needle = text.to_lowercase();
                let mut rows: Vec<Row> = recents
                    .iter()
                    .filter(|r| host_of(r) == host && r.path.to_lowercase().contains(&needle))
                    .map(|r| recent_row(r))
                    .collect();
                let mut seen: BTreeSet<String> = rows.iter().map(|r| r.path.clone()).collect();
                let mut confirmed: Vec<(u64, &RecentLocation, &PathInspection)> = recents
                    .iter()
                    .filter(|r| host_of(r) != host && r.path.to_lowercase().contains(&needle))
                    .filter_map(|r| {
                        let asked = key_on(host.as_deref(), &self.asked_path(state, r));
                        match self.inspections.get(&asked)? {
                            Inspection::Inspected { inspection, order }
                                if inspection.exists && inspection.is_directory =>
                            {
                                Some((*order, *r, inspection))
                            }
                            _ => None,
                        }
                    })
                    .collect();
                confirmed.sort_by_key(|(order, ..)| *order);
                for (_, item, inspection) in confirmed {
                    let path = inspection.resolved_path.clone();
                    if !seen.insert(path.clone()) {
                        continue;
                    }
                    rows.push(Row {
                        kind: Kind::Recent,
                        name: paths::basename(&path).to_owned(),
                        host: host.clone(),
                        repo_root: inspection.repo_root.clone().filter(|root| *root == path),
                        last_seen: Some(item.last_seen.clone()),
                        identity: None,
                        path,
                    });
                }
                rows
            }
            address => {
                let searched = match &address {
                    Address::Search { text, .. } => text.clone(),
                    _ => String::new(),
                };
                let needle = paths::expand(&searched, &self.home(state, None)).to_lowercase();
                let machine_row = |name: &str, host: Option<String>| Row {
                    kind: Kind::Machine,
                    path: "~/".into(),
                    name: format!("{name}:"),
                    host,
                    repo_root: None,
                    last_seen: None,
                    identity: None,
                };
                let mut rows: Vec<Row> = match &address {
                    Address::Ambiguous { machines, .. } => machines
                        .iter()
                        .map(|m| match &m.host {
                            Some(host) => machine_row(&m.name, Some(host.clone())),
                            None => machine_row(&state.facts.home_name, None),
                        })
                        .collect(),
                    _ => address::machines_named(&searched, outposts)
                        .into_iter()
                        .map(|o| machine_row(&o.name, Some(o.id.clone())))
                        .collect(),
                };
                if !matches!(address, Address::Ambiguous { .. }) {
                    rows.extend(
                        recents
                            .iter()
                            .filter(|r| {
                                let shown = match host_of(r) {
                                    Some(h) => {
                                        format!(
                                            "{}:{}",
                                            machine_name(&offered(state, outposts), Some(&h)),
                                            r.path
                                        )
                                    }
                                    None => r.path.clone(),
                                };
                                shown.to_lowercase().contains(&needle)
                            })
                            .map(|r| recent_row(r)),
                    );
                }
                rows
            }
        }
    }

    pub(crate) fn active_row_key(&self, state: &State, rows: Option<&[Row]>) -> Option<String> {
        let at = match (self.showing(), rows) {
            (Showing::Locations, Some(rows)) => self.selected(rows),
            (Showing::Locations, None) => None,
            _ => self.highlighted_at(state),
        };
        at.map(|i| self.row_key(i))
    }

    fn highlighted_at(&self, state: &State) -> Option<usize> {
        match (&self.place, &self.places) {
            (Some(place), _) => place.highlighted_at(),
            (None, Some(_)) => self.place_highlighted_at(state),
            (None, None) => self.selected(&self.rows(state)),
        }
    }

    fn row_key(&self, i: usize) -> String {
        format!("{}.row.{i}", self.list_key().replace(".locations", ""))
    }

    pub(crate) fn selected(&self, rows: &[Row]) -> Option<usize> {
        let highlight = self.highlight.as_ref()?;
        rows.iter().position(|r| r.id() == *highlight)
    }

    fn first_row(&self, state: &State) -> Option<usize> {
        self.first_row_in(state, &self.rows(state))
    }

    fn waits_for_rows(&self) -> bool {
        match self.repositories {
            Reading::Off | Reading::Failed(_) => false,
            Reading::Asking => true,
            Reading::Read { .. } => !self.fresh,
        }
    }

    fn first_row_in(&self, state: &State, rows: &[Row]) -> Option<usize> {
        match self.address(state) {
            Address::Browse { .. } => None,
            _ if !self.fresh || rows.is_empty() => None,
            _ if matches!(self.repositories, Reading::Asking) => None,
            _ => Some(0),
        }
    }

    pub(crate) fn worktree_name(&self) -> String {
        let Some(place) = &self.place else {
            return String::new();
        };
        match place.branch.text.trim() {
            "" => self
                .names
                .get(&key_on(place.host.as_deref(), &place.repo))
                .cloned()
                .unwrap_or_default(),
            typed => typed.to_owned(),
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub(crate) fn stalled<'a>(&self, state: &'a State) -> Option<&'a OutpostInfo> {
        let host = self.busy.as_ref()?.host()?;
        outpost(outposts(state), host).filter(|o| o.state == "stalled")
    }

    pub(crate) fn asking(&self, state: &State) -> bool {
        let Address::Browse { path, machine, .. } = self.address(state) else {
            return false;
        };
        self.showing() == Showing::Locations
            && machine.host.is_some()
            && reachable(outposts(state), machine.host.as_deref())
            && matches!(
                self.listing(state, machine.host.as_deref(), &split_browse(&path).0),
                Some(Listing::Pending { .. })
            )
    }
}

impl Where {
    pub(crate) fn rows(&self) -> Vec<WhereRow> {
        let Some(info) = &self.info else {
            return Vec::new();
        };
        let typed = self.branch.text.trim().to_lowercase();
        let mut rows = vec![WhereRow::New {
            current: false,
            branch: info.default_branch.clone(),
        }];
        if info.current_branch != info.default_branch {
            rows.push(WhereRow::New {
                current: true,
                branch: info.current_branch.clone(),
            });
        }
        rows.push(WhereRow::Main {
            branch: info.current_branch.clone(),
        });
        rows.extend(
            info.worktrees
                .iter()
                .filter(|w| w.path != self.repo && w.branch.to_lowercase().contains(&typed))
                .map(|w| WhereRow::Existing {
                    path: w.path.clone(),
                    branch: w.branch.clone(),
                    created_at: w.created_at.clone(),
                }),
        );
        rows
    }

    pub(crate) fn highlighted(&self) -> Option<WhereRow> {
        let highlight = self.highlight.as_ref()?;
        self.rows().into_iter().find(|r| r == highlight)
    }

    fn highlighted_at(&self) -> Option<usize> {
        let highlight = self.highlight.as_ref()?;
        self.rows().iter().position(|r| r == highlight)
    }

    fn aimed(&self, memory: Memory) -> Option<usize> {
        self.info.as_ref()?;
        let rows = self.rows();
        let typed = self.branch.text.trim();
        Some(if !typed.is_empty() {
            rows.iter()
                .position(|r| matches!(r, WhereRow::Existing { branch, .. } if branch == typed))
                .or_else(|| {
                    let from = self.from.as_deref()?;
                    rows.iter()
                        .position(|r| matches!(r, WhereRow::New { branch, .. } if branch == from))
                })
                .unwrap_or(0)
        } else if memory == Memory::NewWorktree {
            0
        } else {
            rows.iter()
                .position(|r| matches!(r, WhereRow::Main { .. }))
                .unwrap_or(0)
        })
    }
}

pub(crate) fn memory(state: &State, repo: &str, host: Option<&str>) -> Memory {
    remembered(state, repo, host).unwrap_or(Memory::MainRepo)
}

fn this(state: &mut State, which: Which, opening: u64) -> Option<&mut Launcher> {
    state
        .window
        .launching
        .launcher_mut(which)
        .filter(|l| l.opening == opening)
}

fn this_ref(state: &State, which: Which, opening: u64) -> Option<&Launcher> {
    state
        .window
        .launching
        .launcher(which)
        .filter(|l| l.opening == opening)
}

fn current(
    state: &mut State,
    which: Which,
    opening: u64,
    generation: u64,
) -> Option<&mut Launcher> {
    this(state, which, opening).filter(|l| l.generation == generation)
}

fn learn_home(
    state: &mut State,
    which: Which,
    opening: u64,
    host: Option<&str>,
    home: Option<String>,
) {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return;
    };
    match host {
        None => state.window.launching.home = home,
        Some(host) => {
            if let Some(launcher) = this(state, which, opening) {
                launcher.homes.insert(host.to_owned(), home);
            }
        }
    }
}

pub(crate) fn opened(state: &mut State, which: Which, tx: &mut Tx) {
    let home_only = outposts(state).is_empty().then_some(true);
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let opening = launcher.opening;
    if launcher.choosing.is_none() && routed::enabled(state) {
        let launcher = state.window.launching.launcher_mut(which).expect("open");
        launcher.repositories = Reading::Asking;
        routed::read(state, which, opening, tx);
    }
    fetch_wanted(state, which, tx);
    state.ask(
        |id| GetRecentLocationsMessage {
            home_only,
            request_id: Some(id),
            ..GetRecentLocationsMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<RecentLocationsResultMessage> = reply.parse();
            let Some(result) = result.filter(|r| r.success) else {
                if let Some(launcher) = this(state, which, opening) {
                    launcher.problem = Some("Failed to load recent locations".to_owned().into());
                }
                return;
            };
            let launching = &mut state.window.launching;
            if let Some(home) = result.home_path.filter(|h| !h.is_empty()) {
                launching.home = home;
            }
            launching.recents = result.recent_locations;
            let Some(launcher) = this(state, which, opening) else {
                return;
            };
            launcher.fresh = true;
            for showing in [Which::Dialog, Which::Inline] {
                fetch_wanted(state, showing, tx);
            }
            enter_when_rows_arrive(state, which, tx);
        },
        tx,
    );
}

fn request_catalog(state: &mut State, which: Which, opening: u64, host: String, tx: &mut Tx) {
    let Some(launcher) = this(state, which, opening) else {
        return;
    };
    if launcher.catalogs.contains_key(&host) {
        return;
    }
    launcher.catalogs.insert(host.clone(), None);
    let asked = host.clone();
    state.ask(
        |id| AgentCatalogMessage {
            host: asked,
            request_id: Some(id),
            ..AgentCatalogMessage::new()
        },
        move |state, reply, _| {
            let result: Option<AgentCatalogResultMessage> = reply.parse();
            let Some(catalog) = result.filter(|r| r.success).and_then(|r| r.catalog) else {
                return;
            };
            if let Some(launcher) = this(state, which, opening) {
                launcher.catalogs.insert(host, Some(catalog.harnesses));
            }
        },
        tx,
    );
}

fn request_listing(
    state: &mut State,
    which: Which,
    opening: u64,
    host: Option<&str>,
    dir: &str,
    tx: &mut Tx,
) {
    let now_ms = state.wall_ms();
    let Some(launcher) = this_ref(state, which, opening) else {
        return;
    };
    if launcher.listing(state, host, dir).is_some() {
        return;
    }
    let [asked_key, _] = launcher.listing_keys(state, host, dir);
    let launcher = this(state, which, opening).expect("the launcher is open");
    launcher
        .listings
        .insert(asked_key.clone(), Listing::Pending { started_ms: now_ms });
    if host.is_some() {
        launcher.now_ms = now_ms;
        tx.wake_at(tx.clock() + ASKING_TICK);
    }
    let input_path = if dir == "/" {
        "/".to_owned()
    } else {
        format!("{}/", dir.trim_end_matches('/'))
    };
    let (host, dir) = (host.map(str::to_owned), dir.to_owned());
    let asked_host = host.clone();
    state.ask(
        |id| BrowseDirectoryMessage {
            input_path,
            host: asked_host,
            request_id: Some(id),
            ..BrowseDirectoryMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<BrowseDirectoryResultMessage> = reply.parse();
            learn_home(
                state,
                which,
                opening,
                host.as_deref(),
                result.as_ref().and_then(|r| r.home_path.clone()),
            );
            match result {
                Some(result) if result.success => {
                    let at_ms = state.wall_ms();
                    let Some(launcher) = this_ref(state, which, opening) else {
                        return;
                    };
                    let [known_key, _] = launcher.listing_keys(state, host.as_deref(), &dir);
                    let [directory_key, _] =
                        launcher.listing_keys(state, host.as_deref(), &result.directory);
                    let launcher = this(state, which, opening).expect("the launcher is open");
                    launcher.arrivals += 1;
                    let order = launcher.arrivals;
                    let listed = || Listing::Listed {
                        directory: result.directory.clone(),
                        entries: result.entries.clone(),
                        at_ms,
                        order,
                    };
                    for key in [asked_key, known_key, directory_key] {
                        launcher.listings.insert(key, listed());
                    }
                    fetch_wanted(state, which, tx);
                }
                Some(BrowseDirectoryResultMessage {
                    refused: Some(true),
                    error: Some(why),
                    ..
                }) => {
                    if let Some(launcher) = this(state, which, opening) {
                        launcher.listings.insert(asked_key, Listing::Refused(why));
                    }
                }
                other => {
                    let error = other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Listing failed".into());
                    tell_missing(state, which, opening, host, dir, asked_key, error, tx);
                }
            }
        },
        tx,
    );
}

#[allow(clippy::too_many_arguments)]
fn tell_missing(
    state: &mut State,
    which: Which,
    opening: u64,
    host: Option<String>,
    dir: String,
    key: String,
    error: String,
    tx: &mut Tx,
) {
    state.ask(
        |id| InspectPathMessage {
            path: dir,
            host,
            request_id: Some(id),
            ..InspectPathMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<InspectPathResultMessage> = reply.parse();
            let missing = result.and_then(|r| r.inspection).is_some_and(|i| !i.exists);
            let Some(launcher) = this(state, which, opening) else {
                return;
            };
            launcher.listings.insert(
                key,
                if missing {
                    Listing::Missing
                } else {
                    Listing::Failed(error)
                },
            );
            fetch_wanted(state, which, tx);
        },
        tx,
    );
}

fn request_inspection(
    state: &mut State,
    which: Which,
    opening: u64,
    host: Option<&str>,
    path: &str,
    tx: &mut Tx,
) {
    let key = key_on(host, path);
    let Some(launcher) = this(state, which, opening) else {
        return;
    };
    if launcher.inspections.contains_key(&key) {
        return;
    }
    launcher
        .inspections
        .insert(key.clone(), Inspection::Pending);
    let (host, path) = (host.map(str::to_owned), path.to_owned());
    let asked_host = host.clone();
    state.ask(
        |id| InspectPathMessage {
            path,
            host: asked_host,
            request_id: Some(id),
            ..InspectPathMessage::new()
        },
        move |state, reply, _| {
            let result: Option<InspectPathResultMessage> = reply.parse();
            let inspection = result.filter(|r| r.success).and_then(|r| r.inspection);
            learn_home(
                state,
                which,
                opening,
                host.as_deref(),
                inspection.as_ref().and_then(|i| i.home_path.clone()),
            );
            let Some(launcher) = this(state, which, opening) else {
                return;
            };
            let settled = match inspection {
                Some(inspection) => {
                    launcher.arrivals += 1;
                    Inspection::Inspected {
                        inspection,
                        order: launcher.arrivals,
                    }
                }
                None => Inspection::Failed,
            };
            launcher.inspections.insert(key, settled);
        },
        tx,
    );
}

fn shown_launcher(state: &State, which: Which) -> Option<&Launcher> {
    match which {
        Which::Dialog => state.window.launching.dialog.as_deref(),
        Which::Inline => state.window.launching.shown_inline(),
    }
}

pub(crate) fn follow_highlight(state: &mut State, answered: bool, tx: &mut Tx) -> bool {
    let mut moved = false;
    for which in [Which::Dialog, Which::Inline] {
        moved |= follow_highlight_of(state, which, answered, tx);
    }
    moved
}

fn follow_highlight_of(state: &mut State, which: Which, answered: bool, tx: &mut Tx) -> bool {
    let Some(launcher) = shown_launcher(state, which) else {
        return false;
    };
    let at = match launcher.showing() {
        Showing::Where => launcher.place.as_ref().and_then(Where::highlighted_at),
        Showing::Places => {
            let at = launcher.place_highlighted_at(state);
            if at.is_none() && !launcher.place_rows(state).is_empty() {
                select(state, which, Some(0), tx);
                return true;
            }
            at
        }
        Showing::Locations => {
            let rows = launcher.rows(state);
            let at = launcher.selected(&rows);
            if launcher.highlight.is_some() && at.is_none() {
                select(state, which, (!rows.is_empty()).then_some(0), tx);
                return true;
            }
            if launcher.highlight.is_none() && launcher.first_row_in(state, &rows).is_some() {
                select_first(state, which, tx);
                return true;
            }
            at
        }
    };
    let here = at.map(|at| (at, launcher.drawn.list.get()));
    let changed_under =
        here.is_some() && launcher.kept.is_some() && (launcher.kept != here || answered);
    let whole = launcher.drawn.showed_row_whole();
    if changed_under {
        reveal(state, which, tx);
    }
    let launcher = state
        .window
        .launching
        .launcher_mut(which)
        .expect("the launcher is open");
    launcher.kept = here.filter(|_| changed_under || whole);
    false
}

fn fetch_wanted(state: &mut State, which: Which, tx: &mut Tx) {
    let outposts = outposts(state).to_vec();
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    for o in &outposts {
        if let Some(home) = o.home.clone().filter(|h| !h.is_empty()) {
            launcher.homes.entry(o.id.clone()).or_insert(home);
        }
        if o.reach != "reachable" {
            launcher.forget_unanswered(&o.id);
        }
    }
    let launcher = state.window.launching.launcher(which).expect("open");
    let opening = launcher.opening;
    if launcher.choosing.is_some() {
        if let Address::Browse { path, machine, .. } = launcher.address(state)
            && machine.host.is_none()
        {
            let (dir, _) = split_browse(&path);
            request_listing(state, which, opening, None, &dir, tx);
        }
        return;
    }
    let reachable_hosts: Vec<String> = outposts
        .iter()
        .filter(|o| o.reach == "reachable")
        .map(|o| o.id.clone())
        .collect();
    let mut listings: Vec<(Option<String>, String)> = Vec::new();
    let mut inspections: Vec<(Option<String>, String)> = Vec::new();
    if launcher.fresh {
        for host in &reachable_hosts {
            listings.push((Some(host.clone()), "~".to_owned()));
            let recents = state.window.launching.recents.iter();
            for item in recents.filter(|r| r.host.as_deref() == Some(host)) {
                let trimmed = item.path.trim_end_matches('/');
                let parent = match trimmed.rfind('/') {
                    Some(0) | None => "/",
                    Some(slash) => &trimmed[..slash],
                };
                listings.push((Some(host.clone()), parent.to_owned()));
            }
        }
    }
    let address = match launcher.showing() {
        Showing::Locations => Some(launcher.address(state)),
        _ => None,
    };
    match address {
        Some(Address::Browse { path, machine, .. }) => {
            let host = machine.host;
            let (dir, _) = split_browse(&path);
            if reachable(&outposts, host.as_deref()) {
                listings.push((host.clone(), dir.clone()));
            }
            if !outposts.is_empty()
                && matches!(
                    launcher.listing(state, host.as_deref(), &dir),
                    Some(Listing::Missing)
                )
            {
                listings.extend(
                    std::iter::once(None)
                        .chain(outposts.iter().map(|o| Some(o.id.clone())))
                        .filter(|h| *h != host && reachable(&outposts, h.as_deref()))
                        .map(|h| (h, dir.clone())),
                );
            }
        }
        Some(Address::Search {
            text,
            machine: Some(machine),
            ..
        }) if reachable(&outposts, machine.host.as_deref()) => {
            let needle = text.to_lowercase();
            inspections.extend(
                state
                    .window
                    .launching
                    .recents
                    .iter()
                    .filter(|r| {
                        host_of(r) != machine.host && r.path.to_lowercase().contains(&needle)
                    })
                    .map(|r| (machine.host.clone(), launcher.asked_path(state, r))),
            );
        }
        _ => {}
    }
    for host in reachable_hosts {
        request_catalog(state, which, opening, host, tx);
    }
    for (host, dir) in listings {
        request_listing(state, which, opening, host.as_deref(), &dir, tx);
    }
    for (host, path) in inspections {
        request_inspection(state, which, opening, host.as_deref(), &path, tx);
    }
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    for which in [Which::Dialog, Which::Inline] {
        fetch_wanted(state, which, tx);
    }
}

pub(crate) fn tick(state: &mut State, tx: &mut Tx) -> bool {
    let now_ms = state.wall_ms();
    let clock = tx.clock();
    let mut counted = false;
    for which in [Which::Dialog, Which::Inline] {
        let Some(launcher) = shown_launcher(state, which) else {
            continue;
        };
        let every_ms = if launcher.asking(state) {
            (ASKING_TICK * 1000.0) as i64
        } else if launcher.stalled(state).is_some() {
            (STARTING_TICK * 1000.0) as i64
        } else {
            continue;
        };
        let launcher = state.window.launching.launcher_mut(which).expect("open");
        if now_ms >= launcher.now_ms + every_ms {
            launcher.now_ms = now_ms;
            counted = true;
        }
        let next = (launcher.now_ms + every_ms - now_ms).max(1) as f64 / 1000.0;
        tx.wake_at(clock + next);
    }
    counted
}

pub(crate) fn field_mut(state: &mut State, which: Which) -> &mut TextEdit {
    let launcher = state
        .window
        .launching
        .launcher_mut(which)
        .expect("the launcher is open");
    match (&mut launcher.place, &mut launcher.places) {
        (Some(place), _) => &mut place.branch,
        (None, Some(places)) => &mut places.filter,
        (None, None) => &mut launcher.query,
    }
}

pub(crate) fn edited(state: &mut State, which: Which, tx: &mut Tx) {
    if note::edited(state, which) {
        return;
    }
    let memory = match state
        .window
        .launching
        .launcher(which)
        .and_then(|l| l.place.as_ref())
    {
        Some(place) => memory(state, &place.repo, place.host.as_deref()),
        None => {
            match state.window.launching.launcher_mut(which) {
                Some(launcher) if launcher.places.is_some() => {
                    launcher.problem = None;
                    select(state, which, Some(0), tx);
                }
                _ => query_changed(state, which, tx),
            }
            return;
        }
    };
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.problem = None;
    let aimed = launcher.place.as_ref().and_then(|p| p.aimed(memory));
    select(state, which, aimed, tx);
}

fn query_changed(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.generation += 1;
    launcher.problem = None;
    select_first(state, which, tx);
    fetch_wanted(state, which, tx);
}

fn replaced(edit: &TextEdit, text: String) -> TextEdit {
    let mut new = TextEdit::new(text);
    new.anchor = new.text.len();
    new.focus = new.text.len();
    new.focused = edit.focused;
    new
}

pub(crate) fn set_query(state: &mut State, which: Which, text: String, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    launcher.query = replaced(&launcher.query, text);
    query_changed(state, which, tx);
}

pub(crate) fn on_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return false;
    };
    if launcher.is_busy() {
        if ev.key == Key::Escape && launcher.stalled(state).is_some() {
            background(state, which, tx);
        }
        return true;
    }
    if agent_key(state, which, ev, tx) {
        return true;
    }
    if let Some(taken) = note::on_key(state, which, ev, tx) {
        return taken;
    }
    if toggles_tips(state.window.launching.launcher(which), &ev.key) {
        keep_tips(!tips_shown());
        return true;
    }
    let accel = |spec: &str| {
        Chord::parse(spec)
            .expect("a launcher chord parses")
            .matches_tx_on(ev, tx, attn_ui::platform())
    };
    let launcher = state
        .window
        .launching
        .launcher(which)
        .expect("the launcher is open");
    if launcher.showing() == Showing::Places {
        let chords = PlaceChords {
            terminal: accel("mod+enter"),
            pin: accel(routed::pin_chord()),
            default: accel(routed::default_chord()),
        };
        return places_key(state, which, ev, chords, tx);
    }
    let rows = launcher.rows(state);
    let at_end = caret_at_end(launcher.field());
    let choosing = launcher.place.as_ref().map(Where::rows);
    let branch_empty = launcher
        .place
        .as_ref()
        .is_some_and(|p| p.branch.text.is_empty());
    let selected = launcher.highlighted_at(state);
    let browsing = matches!(launcher.address(state), Address::Browse { .. });
    match ev.key {
        Key::Down | Key::Up if ev.mods == rune::Mods::default() => {
            let len = choosing.as_ref().map_or(rows.len(), Vec::len);
            if len > 0 {
                let next = match (ev.key == Key::Down, selected) {
                    (true, None) => 0,
                    (true, Some(i)) => (i + 1) % len,
                    (false, None | Some(0)) => len - 1,
                    (false, Some(i)) => i - 1,
                };
                select(state, which, Some(next), tx);
            }
            true
        }
        Key::Enter => {
            let terminal = accel("mod+enter");
            match choosing {
                Some(where_rows) => {
                    if let Some(row) = selected.and_then(|i| where_rows.get(i)).cloned() {
                        launch(state, which, None, terminal, Some(row), tx);
                    }
                }
                None => {
                    let row = selected.and_then(|i| rows.get(i)).cloned();
                    if row.is_some() || browsing {
                        launch(state, which, row, terminal, None, tx);
                    } else if launcher.waits_for_rows() {
                        let text = launcher.query.text.clone();
                        let launcher = state.window.launching.launcher_mut(which).expect("open");
                        launcher.enter_waits = Some((text, terminal));
                    } else if launcher.unread_repositories().is_some() {
                        routed::try_again(state, which, tx);
                    }
                }
            }
            true
        }
        Key::Tab if ev.mods == rune::Mods::default() => {
            tab(state, which, tx);
            true
        }
        Key::Right if ev.mods == rune::Mods::default() && at_end && choosing.is_none() => {
            match selected
                .and_then(|i| rows.get(i))
                .filter(|r| r.kind == Kind::Repository)
            {
                Some(row) => {
                    open_places(state, which, row.clone(), tx);
                    true
                }
                None => false,
            }
        }
        Key::Escape => {
            step_back(state, which, tx);
            true
        }
        Key::Backspace if choosing.is_some() && accel("mod+backspace") => {
            if let Some(WhereRow::Existing { path, .. }) =
                selected.and_then(|i| choosing.as_ref()?.get(i)).cloned()
            {
                let launcher = state.window.launching.launcher_mut(which).expect("open");
                launcher.problem = None;
                delete_worktree(state, which, path, tx);
                true
            } else {
                false
            }
        }
        Key::Backspace if choosing.is_some() && branch_empty => {
            step_back(state, which, tx);
            true
        }
        _ => false,
    }
}

fn caret_at_end(edit: &TextEdit) -> bool {
    edit.anchor == edit.focus && edit.focus == edit.text.len()
}

struct PlaceChords {
    terminal: bool,
    pin: bool,
    default: bool,
}

fn places_key(
    state: &mut State,
    which: Which,
    ev: &KeyEvent,
    chords: PlaceChords,
    tx: &mut Tx,
) -> bool {
    let launcher = state.window.launching.launcher(which).expect("open");
    let rows = launcher.place_rows(state);
    let selected = launcher.place_highlighted_at(state);
    let field = launcher.field();
    let (at_end, at_start) = (caret_at_end(field), field.focus == 0 && field.anchor == 0);
    let plain = ev.mods == rune::Mods::default();
    match ev.key {
        _ if chords.pin => routed::toggle_pin(state, which, tx),
        _ if chords.default => routed::toggle_default(state, which, tx),
        Key::Down | Key::Up if plain => {
            if !rows.is_empty() {
                let next = match (ev.key == Key::Down, selected) {
                    (true, None) => 0,
                    (true, Some(i)) => (i + 1) % rows.len(),
                    (false, None | Some(0)) => rows.len() - 1,
                    (false, Some(i)) => i - 1,
                };
                select(state, which, Some(next), tx);
            }
        }
        Key::Enter => {
            if let Some(row) = selected.and_then(|i| rows.get(i)).cloned() {
                start_place(state, which, row, chords.terminal, tx);
            }
        }
        Key::Right if plain && at_end => match selected.and_then(|i| rows.get(i)).cloned() {
            Some(PlaceRow::Clone { spot, path, .. }) => {
                open_where(state, which, path, spot.host, tx)
            }
            _ => return false,
        },
        Key::Left if plain && at_start => step_back(state, which, tx),
        Key::Backspace if plain && field.text.is_empty() => step_back(state, which, tx),
        Key::Escape => step_back(state, which, tx),
        Key::Tab if plain => {}
        _ => return false,
    }
    true
}

fn open_places(state: &mut State, which: Which, row: Row, tx: &mut Tx) {
    let Some(identity) = row.identity else {
        return;
    };
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let machine = match launcher.address(state) {
        Address::Search { machine, .. } => machine,
        _ => None,
    };
    let launcher = state.window.launching.launcher_mut(which).expect("open");
    launcher.generation += 1;
    launcher.problem = None;
    launcher.places = Some(Places {
        identity,
        name: row.name,
        machine,
        filter: replaced(&launcher.query, String::new()),
        highlight: None,
    });
    select(state, which, Some(0), tx);
}

fn start_place(state: &mut State, which: Which, row: PlaceRow, terminal: bool, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let Some(places) = &launcher.places else {
        return;
    };
    let identity = places.identity.clone();
    match row {
        PlaceRow::Auto => {
            let host = launcher.wire_host(state, places.machine.as_ref());
            launch_repository(state, which, identity, host, terminal, tx);
        }
        PlaceRow::CloneHere { spot } => {
            launch_repository(state, which, identity, Some(spot.id), terminal, tx);
        }
        PlaceRow::Clone { spot, path, branch } => {
            let row = Row {
                kind: Kind::Recent,
                name: paths::basename(&path).to_owned(),
                repo_root: Some(path.clone()),
                path,
                host: spot.host,
                last_seen: None,
                identity: None,
            };
            launch(
                state,
                which,
                Some(row),
                terminal,
                Some(WhereRow::Main { branch }),
                tx,
            );
        }
        PlaceRow::Away { spot, why } => {
            let launcher = state.window.launching.launcher_mut(which).expect("open");
            launcher.problem = Some(format!("{} cannot start it now: {why}", spot.name).into());
        }
    }
}

pub(crate) fn tips_shown() -> bool {
    crate::frame::pref_string(TIPS_PREF).as_deref() != Some(TIPS_DISMISSED)
}

fn keep_tips(shown: bool) {
    crate::frame::set_pref_string(TIPS_PREF, if shown { "" } else { TIPS_DISMISSED });
}

fn toggles_tips(launcher: Option<&Launcher>, key: &Key) -> bool {
    let Some(launcher) = launcher else {
        return false;
    };
    matches!(key, Key::Text(t) if t == "?")
        && launcher.choosing.is_none()
        && launcher.field().text.is_empty()
}

pub(crate) fn dismiss_tips(_: &mut State) {
    keep_tips(false);
}

pub(crate) fn show_tips(state: &mut State, tx: &mut Tx) {
    keep_tips(true);
    if state.window.launching.launcher(Which::Dialog).is_none() {
        crate::picker::new_session(state, Direction::Vertical, None, tx);
    }
}

fn step_back(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if launcher.is_busy() {
        if launcher.stalled(state).is_some() {
            background(state, which, tx);
        }
        return;
    }
    let launcher = state.window.launching.launcher_mut(which).expect("open");
    launcher.problem = None;
    launcher.generation += 1;
    if let Some(place) = launcher.place.take() {
        match &mut launcher.places {
            Some(places) => {
                places.filter.focused = place.branch.focused;
                reveal(state, which, tx);
            }
            None => {
                launcher.query.focused = place.branch.focused;
                select_first(state, which, tx);
            }
        }
    } else if let Some(places) = launcher.places.take() {
        launcher.query.focused = places.filter.focused;
        reveal(state, which, tx);
    } else if !launcher.query.text.is_empty() {
        launcher.query = replaced(&launcher.query, String::new());
        select_first(state, which, tx);
    } else if which == Which::Dialog {
        close(state, tx);
    }
}

fn background(state: &mut State, which: Which, tx: &mut Tx) {
    match which {
        Which::Dialog => close(state, tx),
        Which::Inline => state.window.launching.inline = None,
    }
}

pub(crate) fn escape(state: &mut State, tx: &mut Tx) {
    step_back(state, Which::Dialog, tx);
}

pub(crate) fn dismiss(state: &mut State, tx: &mut Tx) {
    if state
        .window
        .launching
        .launcher(Which::Dialog)
        .is_some_and(|l| !l.is_busy() || l.stalled(state).is_some())
    {
        close(state, tx);
    }
}

fn tab(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if launcher.showing() != Showing::Locations {
        return;
    }
    let rows = launcher.rows(state);
    let row = launcher.selected(&rows).and_then(|i| rows.get(i)).cloned();
    if launcher.choosing.is_some() {
        complete_first(state, which, row, tx);
        return;
    }
    if let Some(row) = row.clone().filter(|r| r.kind == Kind::Repository) {
        open_places(state, which, row, tx);
        return;
    }
    let agent = launcher.agent(state) != TERMINAL;
    if agent && let Some(root) = row.as_ref().and_then(|r| r.repo_root.clone()) {
        let host = row.as_ref().and_then(|r| r.host.clone());
        open_where(state, which, root, host, tx);
        return;
    }
    if agent
        && row.is_none()
        && let Address::Browse { path, machine, .. } = launcher.address(state)
    {
        let host = machine.host;
        let path = paths::normalize(&path, &launcher.home(state, host.as_deref()));
        match launcher.known_repo(state, host.as_deref(), &path) {
            Some(true) => {
                open_where(state, which, path, host, tx);
                return;
            }
            Some(false) => {}
            None => {
                let (opening, generation) = (launcher.opening, launcher.generation);
                let asked_host = host.clone();
                state.ask(
                    |id| InspectPathMessage {
                        path,
                        host: asked_host,
                        request_id: Some(id),
                        ..InspectPathMessage::new()
                    },
                    move |state, reply, tx| {
                        let Some(launcher) = current(state, which, opening, generation) else {
                            return;
                        };
                        let result: Option<InspectPathResultMessage> = reply.parse();
                        match result {
                            Some(InspectPathResultMessage {
                                success: true,
                                inspection: Some(inspection),
                                ..
                            }) => match inspection.repo_root.filter(|r| !r.is_empty()) {
                                Some(root) if root == inspection.resolved_path => {
                                    open_where(state, which, root, host, tx);
                                }
                                _ => complete_first(state, which, None, tx),
                            },
                            other => {
                                launcher.problem = Some(
                                    other
                                        .and_then(|r| r.error)
                                        .filter(|e| !e.is_empty())
                                        .unwrap_or_else(|| "Failed to inspect path".into())
                                        .into(),
                                );
                            }
                        }
                    },
                    tx,
                );
                return;
            }
        }
    }
    complete_first(state, which, row, tx);
}

fn complete_first(state: &mut State, which: Which, row: Option<Row>, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let row = row.or_else(|| {
        launcher
            .rows(state)
            .into_iter()
            .find(|r| r.kind == Kind::Folder)
    });
    if let Some(row) = row {
        let text = completion(launcher, state, &row);
        set_query(state, which, text, tx);
    }
}

pub(crate) fn completion(launcher: &Launcher, state: &State, row: &Row) -> String {
    let machine = machine_of(&offered(state, outposts(state)), row.host.as_deref());
    let path = match row.kind {
        Kind::Machine => return named_address(&machine, &row.path),
        Kind::Elsewhere => row.path.clone(),
        Kind::Recent | Kind::Folder => launcher.display(state, &row.path, row.host.as_deref()),
        Kind::Repository => return row.name.clone(),
    };
    address_of(&machine, &format!("{}/", path.trim_end_matches('/')))
}

fn open_where(state: &mut State, which: Which, repo: String, host: Option<String>, tx: &mut Tx) {
    open_where_for(state, which, repo, host, String::new(), None, tx);
}

fn open_where_for(
    state: &mut State,
    which: Which,
    repo: String,
    host: Option<String>,
    branch: String,
    from: Option<String>,
    tx: &mut Tx,
) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if let Some(refused) = launcher.refusal(state, host.as_deref(), TERMINAL) {
        let launcher = state.window.launching.launcher_mut(which).expect("open");
        launcher.problem = Some(refused);
        return;
    }
    let launcher = state.window.launching.launcher_mut(which).expect("open");
    launcher.generation += 1;
    launcher.problem = None;
    let branch = replaced(launcher.field(), branch);
    launcher.place = Some(Where {
        repo: repo.clone(),
        host: host.clone(),
        info: None,
        branch,
        highlight: None,
        from,
    });
    let (opening, generation) = (launcher.opening, launcher.generation);
    let (asked, asked_host) = (repo.clone(), host.clone());
    state.ask(
        |id| GetRepoInfoMessage {
            repo: asked,
            host: asked_host,
            request_id: Some(id),
            ..GetRepoInfoMessage::new()
        },
        move |state, reply, tx| {
            let memory = memory(state, &repo, host.as_deref());
            let Some(launcher) = current(state, which, opening, generation) else {
                return;
            };
            let result: Option<GetRepoInfoResultMessage> = reply.parse();
            match result {
                Some(GetRepoInfoResultMessage {
                    success: true,
                    info: Some(info),
                    ..
                }) => {
                    let named = key_on(host.as_deref(), &repo);
                    launcher.names.entry(named).or_insert_with(|| {
                        let taken: Vec<String> =
                            info.worktrees.iter().map(|w| w.branch.clone()).collect();
                        worktree_name(&taken)
                    });
                    if let Some(place) = &mut launcher.place {
                        place.info = Some(info);
                        let aimed = place.aimed(memory);
                        select(state, which, aimed, tx);
                    }
                }
                other => {
                    launcher.problem = Some(
                        other
                            .and_then(|r| r.error)
                            .filter(|e| !e.is_empty())
                            .unwrap_or_else(|| "Failed to read repository".into())
                            .into(),
                    );
                }
            }
        },
        tx,
    );
}

#[derive(Clone)]
struct Start {
    which: Which,
    opening: u64,
    profile: String,
    agent: String,
    kind: Option<&'static str>,
    yolo: bool,
    host: Option<String>,
    desktop: Option<String>,
    anchor: Option<String>,
    direction: Direction,
    replaces: Option<String>,
}

impl Start {
    fn spawn(&self, path: String, worktree: Option<LaunchWorktree>) -> Spawn {
        Spawn {
            path,
            agent: self.agent.clone(),
            kind: self.kind,
            yolo: self.yolo,
            desktop: self.desktop.clone(),
            anchor: self.anchor.clone(),
            direction: self.direction,
            label: None,
            host: self.host.clone(),
            worktree,
            repository: None,
            command: None,
        }
    }
}

fn select_first(state: &mut State, which: Which, tx: &mut Tx) {
    let first = state
        .window
        .launching
        .launcher(which)
        .and_then(|launcher| launcher.first_row(state));
    select(state, which, first, tx);
}

fn select(state: &mut State, which: Which, at: Option<usize>, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let location = match launcher.showing() {
        Showing::Locations => at.and_then(|i| launcher.rows(state).get(i).map(Row::id)),
        _ => None,
    };
    let place_row = match launcher.showing() {
        Showing::Places => at.and_then(|i| launcher.place_rows(state).into_iter().nth(i)),
        _ => None,
    };
    let launcher = state
        .window
        .launching
        .launcher_mut(which)
        .expect("the launcher is open");
    match (&mut launcher.place, &mut launcher.places) {
        (Some(place), _) => place.highlight = at.and_then(|i| place.rows().get(i).cloned()),
        (None, Some(places)) => places.highlight = place_row,
        (None, None) => launcher.highlight = location,
    }
    reveal(state, which, tx);
}

fn reveal(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let row = match launcher.highlighted_at(state) {
        None | Some(0) => None,
        Some(i) => Some(launcher.row_key(i)),
    };
    attn_ui::finder::reveal(tx, launcher.list_key(), row);
}

fn launch(
    state: &mut State,
    which: Which,
    row: Option<Row>,
    terminal: bool,
    destination: Option<WhereRow>,
    tx: &mut Tx,
) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if launcher.is_busy() {
        return;
    }
    if launcher.choosing.is_some() {
        choose(state, which, row, tx);
        return;
    }
    if let Some(row) = row
        .as_ref()
        .filter(|r| matches!(r.kind, Kind::Machine | Kind::Elsewhere))
    {
        let text = completion(launcher, state, row);
        set_query(state, which, text, tx);
        return;
    }
    let address = launcher.address(state);
    if let Some(identity) = row
        .as_ref()
        .filter(|r| r.kind == Kind::Repository)
        .and_then(|r| r.identity.clone())
    {
        let machine = match &address {
            Address::Search { machine, .. } => machine.as_ref(),
            _ => None,
        };
        let host = launcher.wire_host(state, machine);
        launch_repository(state, which, identity, host, terminal, tx);
        return;
    }
    let browsed = match &address {
        Address::Browse { path, machine, .. } => Some((path.clone(), machine.host.clone())),
        _ => None,
    };
    let host = match (&launcher.place, &row) {
        (Some(place), _) => place.host.clone(),
        (None, Some(row)) => row.host.clone(),
        (None, None) => browsed.as_ref().and_then(|(_, host)| host.clone()),
    };
    let typed = match (&launcher.place, &row, browsed) {
        (None, None, Some((path, _))) => Some(paths::normalize(
            &path,
            &launcher.home(state, host.as_deref()),
        )),
        _ => None,
    };
    let Some(start) = prepare_start(state, which, host.clone(), false, terminal, tx) else {
        return;
    };
    under_way(state, which, host.clone(), tx);
    let Some(typed) = typed else {
        let (path, repo) = row.map_or((None, None), |r| (Some(r.path), r.repo_root));
        to_destination(state, start, path, repo, destination, tx);
        return;
    };
    let asked = typed.clone();
    state.ask(
        |id| InspectPathMessage {
            path: asked,
            host,
            request_id: Some(id),
            ..InspectPathMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<InspectPathResultMessage> = reply.parse();
            let (inspection, refusal) = result.map_or((None, None), |r| {
                (r.inspection, r.error.filter(|_| r.refused == Some(true)))
            });
            match inspection {
                Some(inspection) if inspection.exists && inspection.is_directory => {
                    let path = inspection.resolved_path;
                    let repo = inspection.repo_root.filter(|root| *root == path);
                    to_destination(state, start, Some(path), repo, None, tx);
                }
                _ => {
                    let why = refusal.unwrap_or_else(|| format!("Directory not found: {typed}"));
                    failed(state, &start, None, why, tx);
                }
            }
        },
        tx,
    );
}

fn prepare_start(
    state: &mut State,
    which: Which,
    host: Option<String>,
    routed: bool,
    terminal: bool,
    tx: &mut Tx,
) -> Option<Start> {
    let launcher = state.window.launching.launcher(which)?;
    let agent = if terminal {
        TERMINAL.to_owned()
    } else {
        launcher.agent(state)
    };
    if agent.is_empty() {
        crate::picker::ask_for_harness(state, which, tx);
        return None;
    }
    if let Some(refused) = launcher
        .refusal(state, host.as_deref(), &agent)
        .filter(|_| !routed)
    {
        let launcher = state.window.launching.launcher_mut(which).expect("open");
        launcher.problem = Some(refused);
        return None;
    }
    Some(Start {
        which,
        opening: launcher.opening,
        profile: state.facts.profiles.selected.clone(),
        yolo: agent != TERMINAL && launcher.choice.yolo_for(state, &agent),
        kind: crate::picker::kind_of(state, &agent),
        agent,
        host,
        desktop: launcher.desktop.clone(),
        anchor: launcher.anchor.clone(),
        direction: launcher.direction,
        replaces: launcher.replaces.clone(),
    })
}

pub(crate) fn enter_when_rows_arrive(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let Some((text, terminal)) = launcher.enter_waits.clone() else {
        return;
    };
    if launcher.waits_for_rows() {
        return;
    }
    let row = launcher
        .highlighted_at(state)
        .or_else(|| launcher.first_row(state))
        .and_then(|i| launcher.rows(state).get(i).cloned());
    let unchanged = launcher.query.text == text;
    state
        .window
        .launching
        .launcher_mut(which)
        .expect("open")
        .enter_waits = None;
    if let Some(row) = row.filter(|_| unchanged) {
        launch(state, which, Some(row), terminal, None, tx);
    }
}

fn under_way(state: &mut State, which: Which, host: Option<String>, tx: &mut Tx) {
    let at_ms = state.wall_ms();
    let launcher = state.window.launching.launcher_mut(which).expect("open");
    launcher.generation += 1;
    launcher.busy = Some(Busy::Starting(Starting { host, at_ms }));
    launcher.problem = None;
    launcher.now_ms = at_ms;
    if state
        .window
        .launching
        .launcher(which)
        .is_some_and(|l| l.stalled(state).is_some())
    {
        tx.wake_at(tx.clock() + STARTING_TICK);
    }
}

fn launch_repository(
    state: &mut State,
    which: Which,
    identity: String,
    host: Option<String>,
    terminal: bool,
    tx: &mut Tx,
) {
    if state
        .window
        .launching
        .launcher(which)
        .is_none_or(Launcher::is_busy)
    {
        return;
    }
    let on_outpost = host
        .clone()
        .filter(|h| outpost(outposts(state), h).is_some());
    let Some(start) = prepare_start(
        state,
        which,
        on_outpost.clone(),
        host.is_none(),
        terminal,
        tx,
    ) else {
        return;
    };
    let start = Start { host, ..start };
    under_way(state, which, on_outpost, tx);
    let spawn = Spawn {
        repository: Some(identity),
        ..start.spawn(String::new(), None)
    };
    begin(state, start, spawn, None, tx);
}

fn to_destination(
    state: &mut State,
    start: Start,
    path: Option<String>,
    repo: Option<String>,
    destination: Option<WhereRow>,
    tx: &mut Tx,
) {
    let host = start.host.clone();
    let place = this_ref(state, start.which, start.opening).and_then(|l| {
        l.place
            .as_ref()
            .map(|p| (p.repo.clone(), l.worktree_name()))
    });
    let repo = place.as_ref().map(|(repo, _)| repo.clone()).or(repo);
    let destination = destination.or_else(|| {
        let repo = repo.as_ref()?;
        Some(
            if start.agent != TERMINAL
                && start.replaces.is_none()
                && memory(state, repo, host.as_deref()) == Memory::NewWorktree
            {
                WhereRow::New {
                    current: false,
                    branch: String::new(),
                }
            } else {
                WhereRow::Main {
                    branch: String::new(),
                }
            },
        )
    });
    match (destination, repo) {
        (Some(WhereRow::New { branch: from, .. }), Some(repo)) => {
            let name = match place {
                Some((_, name)) => name,
                None => match this(state, start.which, start.opening) {
                    Some(launcher) => launcher
                        .names
                        .entry(key_on(host.as_deref(), &repo))
                        .or_insert_with(|| worktree_name(&[]))
                        .clone(),
                    None => worktree_name(&[]),
                },
            };
            let worktree = LaunchWorktree {
                branch: name,
                starting_from: (!from.is_empty()).then_some(from),
                ..LaunchWorktree::default()
            };
            let memory = Some((repo.clone(), Memory::NewWorktree));
            let spawn = start.spawn(repo, Some(worktree));
            begin(state, start, spawn, memory, tx);
        }
        (destination, repo) => {
            let target = match &destination {
                Some(WhereRow::Existing { path, .. }) => Some(path.clone()),
                Some(WhereRow::Main { .. }) => repo.clone(),
                _ => path,
            };
            let Some(target) = target else {
                failed(state, &start, None, String::new(), tx);
                return;
            };
            let memory =
                matches!(destination, Some(WhereRow::Main { .. })).then_some(Memory::MainRepo);
            let spawn = start.spawn(target, None);
            begin(state, start, spawn, repo.zip(memory), tx);
        }
    }
}

fn begin(
    state: &mut State,
    start: Start,
    spawn: Spawn,
    memory: Option<(String, Memory)>,
    tx: &mut Tx,
) {
    let (which, opening, replaces) = (start.which, start.opening, start.replaces.clone());
    if let Some(failed) = replaces.as_deref()
        && let Some(agent) = continues(state, failed, &spawn)
    {
        let choices = LaunchChoices {
            agent,
            yolo_mode: Some(spawn.yolo),
        };
        crate::launch_tile::retry_with(state, failed, Some(choices), tx);
        if this(state, which, opening).is_some() {
            crate::picker::leave_for_tile(state, which, tx);
        }
        return;
    }
    let Some(id) = spawn_then(
        state,
        spawn,
        move |state, id, result, tx| match result {
            Ok(()) => {
                if let Some((repo, memory)) = memory
                    && start.agent != TERMINAL
                {
                    remember(state, &repo, start.host.as_deref(), memory);
                }
            }
            Err(error) => failed(state, &start, Some(id), error, tx),
        },
        tx,
    ) else {
        return;
    };
    if let Some(failed) = replaces {
        crate::picker::replace(state, id, failed);
    }
    if this(state, which, opening).is_some() {
        crate::picker::leave_for_tile(state, which, tx);
    }
}

fn continues(state: &State, session: &str, spawn: &Spawn) -> Option<String> {
    let failed = state.facts.sessions.iter().find(|s| s.id == session)?;
    let launch = failed.launch.as_ref()?;
    let any_harness = spawn.agent == crate::picker::CHAT;
    let chat = any_harness || spawn.kind == Some(crate::harness::catalog::CHAT_KIND);
    if failed.host != spawn.host
        || launch.repository != spawn.repository
        || (failed.kind == crate::harness::catalog::CHAT_KIND) != chat
    {
        return None;
    }
    let same_place = match (&spawn.worktree, &launch.worktree) {
        (None, _) if launch.made_worktree.as_deref() == Some(spawn.path.as_str()) => true,
        (None, None) => launch.cwd.as_deref() == Some(spawn.path.as_str()),
        (Some(wanted), Some(was)) => {
            launch.cwd.as_deref() == Some(spawn.path.as_str())
                && wanted.branch == was.branch
                && wanted.starting_from == was.starting_from
                && wanted.existing.unwrap_or(false) == was.existing.unwrap_or(false)
        }
        _ => false,
    };
    let failed_is_listed_as_a_chat =
        crate::picker::kind_of(state, &failed.agent) == Some(crate::harness::catalog::CHAT_KIND);
    same_place.then(|| match (any_harness, failed_is_listed_as_a_chat) {
        (true, true) => String::new(),
        (true, false) => failed.agent.clone(),
        (false, _) => spawn.agent.clone(),
    })
}

fn failed(state: &mut State, start: &Start, id: Option<&str>, error: String, tx: &mut Tx) {
    let machine = machine_name(&offered(state, outposts(state)), start.host.as_deref());
    let tiled = id.is_some_and(|id| crate::picker::placed(state, id));
    let same_profile = state.facts.profiles.selected == start.profile;
    match this(state, start.which, start.opening) {
        Some(launcher) => {
            launcher.busy = None;
            launcher.problem = (!error.is_empty()).then(|| error.into());
        }
        None if !error.is_empty() && !tiled && same_profile => {
            state.window.notify_for_profile(
                start.profile.clone(),
                format!("Starting on {machine} failed: {error}"),
                tx,
            );
        }
        None => {}
    }
}

fn delete_worktree(state: &mut State, which: Which, path: String, tx: &mut Tx) {
    let at_ms = state.wall_ms();
    let profile = state.facts.profiles.selected.clone();
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    if launcher.is_busy() {
        return;
    }
    let opening = launcher.opening;
    let host = launcher.place.as_ref().and_then(|p| p.host.clone());
    launcher.busy = Some(Busy::Deleting {
        host: host.clone(),
        path: path.clone(),
        at_ms,
    });
    launcher.problem = None;
    launcher.now_ms = at_ms;
    if state
        .window
        .launching
        .launcher(which)
        .is_some_and(|l| l.stalled(state).is_some())
    {
        tx.wake_at(tx.clock() + STARTING_TICK);
    }
    state.ask(
        |id| DeleteWorktreeMessage {
            path,
            host,
            request_id: Some(id),
            ..DeleteWorktreeMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<DeleteWorktreeResultMessage> = reply.parse();
            let Some(launcher) = this(state, which, opening) else {
                if !result.as_ref().is_some_and(|r| r.success)
                    && state.facts.profiles.selected == profile
                {
                    let error = result
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Failed to delete worktree".into());
                    state.window.notify_for_profile(profile, error, tx);
                }
                return;
            };
            let deleted = match launcher.busy.take() {
                Some(Busy::Deleting { path, .. }) => path,
                other => {
                    launcher.busy = other;
                    return;
                }
            };
            match result {
                Some(r) if r.success => {
                    if let Some(place) = &mut launcher.place {
                        let at = place.highlighted_at();
                        if let Some(info) = &mut place.info {
                            info.worktrees.retain(|w| w.path != deleted);
                        }
                        let kept = at.map(|i| i.min(place.rows().len().saturating_sub(1)));
                        select(state, which, kept, tx);
                    }
                }
                other => {
                    launcher.problem = Some(
                        other
                            .and_then(|r| r.error)
                            .filter(|e| !e.is_empty())
                            .unwrap_or_else(|| "Failed to delete worktree".into())
                            .into(),
                    );
                }
            }
        },
        tx,
    );
}

pub(crate) fn pick(state: &mut State, which: Which, index: usize, row: Row, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    if launcher.is_busy() {
        return;
    }
    select(state, which, Some(index), tx);
    launch(state, which, Some(row), false, None, tx);
}

pub(crate) fn pick_place(
    state: &mut State,
    which: Which,
    index: usize,
    row: PlaceRow,
    tx: &mut Tx,
) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    if launcher.is_busy() {
        return;
    }
    select(state, which, Some(index), tx);
    start_place(state, which, row, false, tx);
}

pub(crate) fn pick_destination(
    state: &mut State,
    which: Which,
    index: usize,
    row: WhereRow,
    tx: &mut Tx,
) {
    let Some(launcher) = state.window.launching.launcher_mut(which) else {
        return;
    };
    if launcher.is_busy() {
        return;
    }
    select(state, which, Some(index), tx);
    launch(state, which, None, false, Some(row), tx);
}
