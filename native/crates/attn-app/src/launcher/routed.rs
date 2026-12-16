//! The routed launcher (D17 on plot s-99kvcf), while `repository_resolver_enabled` is on: a
//! repository is one row whatever machines hold it, Enter starts it where the home routes it, and
//! → lists its places: Auto, each clone under its machine, and clone here where it is missing.

use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::{
    RecentLocation, RepositoriesReadMessage, RepositoriesReadResultMessage, Repository,
    RepositoryChoiceResultMessage, RepositoryDefaultCloneMessage, RepositoryPinMessage,
    RepositoryPlace,
};
use rune::{KeyPlatform, TextEdit, Tx};

use super::{Kind, Launcher, Machine, Row, RowId, host_of, outposts, this};
use crate::State;
use crate::picker::{Which, paths};

/// The feature the routed launcher is behind.
pub(crate) const RESOLVER: &str = "repository_resolver_enabled";

pub(crate) fn enabled(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, RESOLVER)
}

/// What the home said of its repositories this opening.
pub(crate) enum Reading {
    /// The launcher is today's: the feature was off when it opened, or it chooses a folder.
    Off,
    Asking,
    /// What the home listed, and the machines it named as still listing their clones, whose
    /// repositories arrive with a second read that waits for them.
    Read {
        repositories: Vec<Repository>,
        listing: Vec<String>,
    },
    /// The home could not list them; the launcher lists recents as it does with the feature off.
    Failed,
}

/// A machine a repository can start on, by the id the home names it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub(crate) id: String,
    /// The outpost it is, or none for the home's machine.
    pub(crate) host: Option<String>,
    pub(crate) name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlaceRow {
    /// Where the home routes the start.
    Auto,
    Clone {
        spot: Spot,
        path: String,
        branch: String,
    },
    /// A machine without the repository: a start there clones it first.
    CloneHere { spot: Spot },
    /// A machine whose clones the home could not list.
    Away { spot: Spot, why: String },
}

impl PlaceRow {
    pub(crate) fn spot(&self) -> Option<&Spot> {
        match self {
            PlaceRow::Auto => None,
            PlaceRow::Clone { spot, .. }
            | PlaceRow::CloneHere { spot }
            | PlaceRow::Away { spot, .. } => Some(spot),
        }
    }
}

/// A repository's places, once → opened them.
pub(crate) struct Places {
    pub(crate) identity: String,
    /// The name its row showed.
    pub(crate) name: String,
    /// The machine a `<machine>:` prefix aimed the text at, which alone is listed.
    pub(crate) machine: Option<Machine>,
    /// What filters the places by machine, folder or branch.
    pub(crate) filter: TextEdit,
    pub(crate) highlight: Option<PlaceRow>,
}

impl Launcher {
    pub(crate) fn routed(&self) -> bool {
        !matches!(self.repositories, Reading::Off | Reading::Failed)
    }

    pub(crate) fn asking_repositories(&self) -> bool {
        matches!(self.repositories, Reading::Asking)
    }

    pub(crate) fn repositories(&self) -> &[Repository] {
        match &self.repositories {
            Reading::Read { repositories, .. } => repositories,
            _ => &[],
        }
    }

    fn listing_clones(&self) -> &[String] {
        match &self.repositories {
            Reading::Read { listing, .. } => listing,
            _ => &[],
        }
    }

    /// The machines still listing their clones: one line for the list, with a spinner.
    pub(crate) fn still_listing(&self) -> Option<String> {
        let listing = self.listing_clones();
        (!listing.is_empty()).then(|| {
            format!(
                "{} {} still listing {} clones · {} repositories appear when {} {}",
                listing.join(", "),
                if listing.len() == 1 { "is" } else { "are" },
                if listing.len() == 1 { "its" } else { "their" },
                if listing.len() == 1 { "its" } else { "their" },
                if listing.len() == 1 { "it" } else { "they" },
                if listing.len() == 1 {
                    "answers"
                } else {
                    "answer"
                },
            )
        })
    }

    fn repository(&self, identity: &str) -> Option<&Repository> {
        self.repositories().iter().find(|r| r.identity == identity)
    }

    /// The places of the repository → opened, as the rows its list shows.
    pub(crate) fn place_rows(&self, state: &State) -> Vec<PlaceRow> {
        let Some(places) = &self.places else {
            return Vec::new();
        };
        let outposts = outposts(state);
        let machines: Vec<RepositoryPlace> = match self.repository(&places.identity) {
            Some(repository) => repository.places.clone(),
            None => self
                .repositories()
                .first()
                .map(|r| {
                    r.places
                        .iter()
                        .map(|p| RepositoryPlace {
                            checkouts: Vec::new(),
                            default_clone: None,
                            ..p.clone()
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        let filter = places.filter.text.trim().to_lowercase();
        let mut rows = Vec::new();
        if filter.is_empty() && places.machine.is_none() {
            rows.push(PlaceRow::Auto);
        }
        let recents = &state.window.launching.recents;
        for place in &machines {
            let spot = spot_of(place, outposts);
            if let Some(machine) = &places.machine
                && machine.host != spot.host
            {
                continue;
            }
            let machine_hit = filter.is_empty() || spot.name.to_lowercase().contains(&filter);
            let away = place.unanswered.clone().or_else(|| {
                matches!(place.reach.as_str(), "unreachable" | "connecting")
                    .then(|| "not connected".to_owned())
            });
            if let Some(why) = away {
                if machine_hit {
                    rows.push(PlaceRow::Away { spot, why });
                }
                continue;
            }
            let mut clones: Vec<_> = place
                .checkouts
                .iter()
                .filter(|c| c.main_repo.is_none())
                .collect();
            clones.sort_by_key(|c| {
                (
                    place.default_clone.as_deref() != Some(c.path.as_str()),
                    std::cmp::Reverse(last_seen(recents, &spot.host, &c.path)),
                    c.path.len(),
                )
            });
            if clones.is_empty() {
                if machine_hit {
                    rows.push(PlaceRow::CloneHere { spot });
                }
                continue;
            }
            for clone in clones {
                let hit = machine_hit
                    || paths::basename(&clone.path)
                        .to_lowercase()
                        .contains(&filter)
                    || clone.branch.to_lowercase().contains(&filter);
                if hit {
                    rows.push(PlaceRow::Clone {
                        spot: spot.clone(),
                        path: clone.path.clone(),
                        branch: clone.branch.clone(),
                    });
                }
            }
        }
        rows
    }

    pub(crate) fn place_highlighted_at(&self, state: &State) -> Option<usize> {
        let highlight = self.places.as_ref()?.highlight.as_ref()?;
        self.place_rows(state).iter().position(|r| r == highlight)
    }

    pub(crate) fn place_highlighted(&self, state: &State) -> Option<PlaceRow> {
        let at = self.place_highlighted_at(state)?;
        self.place_rows(state).into_iter().nth(at)
    }

    /// The machine the repository → opened is pinned to.
    pub(crate) fn pinned_to(&self, identity: &str) -> Option<&str> {
        self.repository(identity)?.pinned_to.as_deref()
    }

    /// The default clone of `identity` on the machine `id` names.
    pub(crate) fn default_clone(&self, identity: &str, id: &str) -> Option<&str> {
        self.repository(identity)?
            .places
            .iter()
            .find(|p| p.machine == id)?
            .default_clone
            .as_deref()
    }

    /// Who is not listed because their machine did not answer: one note for the list.
    pub(crate) fn unanswered(&self) -> Option<String> {
        let first = self.repositories().first()?;
        let listing = self.listing_clones();
        let away: Vec<&str> = first
            .places
            .iter()
            .filter(|p| p.unanswered.is_some() && !listing.contains(&p.name))
            .map(|p| p.name.as_str())
            .collect();
        (!away.is_empty()).then(|| {
            format!(
                "{} did not answer · its repositories are not listed",
                away.join(", ")
            )
        })
    }

    /// The home's machine, by the id its places name it with.
    pub(crate) fn home_spot(&self, state: &State) -> Spot {
        let outposts = outposts(state);
        self.repositories()
            .iter()
            .flat_map(|r| &r.places)
            .map(|p| spot_of(p, outposts))
            .find(|s| s.host.is_none())
            .unwrap_or_else(|| Spot {
                id: state.facts.home_name.clone(),
                host: None,
                name: state.facts.home_name.clone(),
            })
    }

    /// What the host a start names, as the wire names it: an outpost's id, the home's machine's id when the start
    /// names it, or none for a start the home routes.
    pub(crate) fn wire_host(&self, state: &State, machine: Option<&Machine>) -> Option<String> {
        let machine = machine?;
        Some(match &machine.host {
            Some(host) => host.clone(),
            None => self.home_spot(state).id,
        })
    }
}

fn spot_of(place: &RepositoryPlace, outposts: &[attn_protocol::OutpostInfo]) -> Spot {
    Spot {
        id: place.machine.clone(),
        host: outposts
            .iter()
            .any(|o| o.id == place.machine)
            .then(|| place.machine.clone()),
        name: place.name.clone(),
    }
}

fn last_seen(recents: &[RecentLocation], host: &Option<String>, path: &str) -> String {
    recents
        .iter()
        .filter(|r| host_of(r) == *host && (r.path == path || r.repo_root.as_deref() == Some(path)))
        .map(|r| r.last_seen.clone())
        .max()
        .unwrap_or_default()
}

/// `identity` as the user names it: `owner/name` on github.com, else in full.
pub(crate) fn short(identity: &str) -> String {
    identity
        .strip_prefix("github.com/")
        .unwrap_or(identity)
        .to_owned()
}

fn named_part(part: &str) -> bool {
    !part.is_empty()
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The identity text names when it is shaped as one: `host/owner/name`, or `owner/name`, which means
/// the one repository of that owner and name the machines hold, else that owner and name on github.com.
fn identity_for(text: &str, known: &[Repository]) -> Option<String> {
    let lower = text.trim().to_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    if !parts.iter().all(|p| named_part(p)) {
        return None;
    }
    match parts.as_slice() {
        [host, _, _] if host.contains('.') => Some(lower.clone()),
        [_, _] => {
            let matching: Vec<&Repository> = known
                .iter()
                .filter(|r| {
                    r.identity.split_once('/').map(|(_, short)| short) == Some(lower.as_str())
                })
                .collect();
            Some(match matching.as_slice() {
                [one] => one.identity.clone(),
                _ => format!("github.com/{lower}"),
            })
        }
        _ => None,
    }
}

/// The repository typed text may offer to clone: one that is exactly a known repository, or that
/// no known repository starts with, so a name typed on the way to a known one offers nothing
/// (F14).
fn offerable(text: &str, known: &[Repository]) -> Option<String> {
    let identity = identity_for(text, known)?;
    let needle = text.trim().to_lowercase();
    if known.iter().any(|r| r.identity == identity) {
        return Some(identity);
    }
    let on_the_way = known
        .iter()
        .any(|r| r.identity.starts_with(&identity) || short(&r.identity).starts_with(&needle));
    (!on_the_way).then_some(identity)
}

/// What a repository's row is called: the folder of the clone named by the text, else of the clone
/// used last, else the repository's name.
fn shown_name(
    repository: &Repository,
    needle: &str,
    recents: &[RecentLocation],
    outposts: &[attn_protocol::OutpostInfo],
) -> String {
    let clones = repository
        .places
        .iter()
        .flat_map(|p| {
            let host = spot_of(p, outposts).host;
            p.checkouts
                .iter()
                .filter(|c| c.main_repo.is_none())
                .map(move |c| (host.clone(), c.path.clone()))
        })
        .collect::<Vec<_>>();
    if !needle.is_empty()
        && !repository.name.to_lowercase().contains(needle)
        && let Some((_, path)) = clones
            .iter()
            .find(|(_, path)| paths::basename(path).to_lowercase().contains(needle))
    {
        return paths::basename(path).to_owned();
    }
    clones
        .iter()
        .max_by_key(|(host, path)| {
            (
                last_seen(recents, host, path),
                std::cmp::Reverse(path.len()),
            )
        })
        .map_or_else(
            || repository.name.clone(),
            |(_, path)| paths::basename(path).to_owned(),
        )
}

fn matches(repository: &Repository, needle: &str) -> bool {
    repository.identity.contains(needle)
        || repository.places.iter().any(|p| {
            p.checkouts
                .iter()
                .any(|c| paths::basename(&c.path).to_lowercase().contains(needle))
        })
}

/// The rows a search lists: each repository once, ranked by how its name meets the text, then
/// the folders outside Git that hold it, once across all machines; a `<machine>:` prefix keeps the
/// folders of that machine.
pub(crate) fn rows(
    launcher: &Launcher,
    state: &State,
    text: &str,
    machine: Option<&Machine>,
) -> Vec<Row> {
    if matches!(launcher.repositories, Reading::Asking) {
        return Vec::new();
    }
    let known = launcher.repositories();
    let outposts = outposts(state);
    let recents = &state.window.launching.recents;
    let mut held: BTreeMap<(Option<String>, &str), &Repository> = BTreeMap::new();
    for repository in known {
        for place in &repository.places {
            let host = spot_of(place, outposts).host;
            for checkout in &place.checkouts {
                held.insert((host.clone(), checkout.path.as_str()), repository);
            }
        }
    }
    let mut ordered: Vec<&RecentLocation> = recents
        .iter()
        .filter(|r| machine.is_none_or(|m| host_of(r) == m.host))
        .collect();
    ordered.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    let repository_of = |r: &RecentLocation| {
        let root = r.repo_root.as_deref().filter(|root| !root.is_empty());
        let host = host_of(r);
        held.get(&(host.clone(), r.path.as_str()))
            .or_else(|| held.get(&(host, root?)))
            .copied()
    };
    let needle = text.trim().to_lowercase();
    let mut repositories: Vec<&Repository> = Vec::new();
    let mut folders: Vec<&RecentLocation> = Vec::new();
    let mut seen_folders = BTreeSet::new();
    if needle.is_empty() {
        let mut order: Vec<Result<&Repository, &RecentLocation>> = Vec::new();
        let mut seen = BTreeSet::new();
        for r in &ordered {
            match repository_of(r) {
                Some(repository) => {
                    if seen.insert(repository.identity.as_str()) {
                        order.push(Ok(repository));
                    }
                }
                None => {
                    if seen_folders.insert(r.path.clone()) {
                        order.push(Err(*r));
                    }
                }
            }
        }
        return order
            .into_iter()
            .map(|item| match item {
                Ok(repository) => repository_row(repository, "", machine, recents, outposts),
                Err(folder) => folder_row(folder),
            })
            .collect();
    }
    let rank = |r: &Repository| {
        let name = r.name.to_lowercase();
        if name == needle || short(&r.identity) == needle {
            0
        } else if name.starts_with(&needle) {
            1
        } else {
            2
        }
    };
    repositories.extend(known.iter().filter(|r| matches(r, &needle)));
    repositories.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.last_used.cmp(&a.last_used))
    });
    for r in &ordered {
        if repository_of(r).is_none()
            && r.path.to_lowercase().contains(&needle)
            && seen_folders.insert(r.path.clone())
        {
            folders.push(*r);
        }
    }
    let mut rows: Vec<Row> = Vec::new();
    if let Some(identity) = offerable(text, known)
        && !repositories.iter().any(|r| r.identity == identity)
    {
        rows.push(Row {
            kind: Kind::Repository,
            path: identity.clone(),
            name: identity.rsplit('/').next().unwrap_or_default().to_owned(),
            host: machine.and_then(|m| m.host.clone()),
            repo_root: None,
            last_seen: None,
            identity: Some(identity),
        });
    }
    rows.extend(
        repositories
            .into_iter()
            .map(|r| repository_row(r, &needle, machine, recents, outposts)),
    );
    rows.extend(folders.into_iter().map(folder_row));
    rows
}

fn repository_row(
    repository: &Repository,
    needle: &str,
    machine: Option<&Machine>,
    recents: &[RecentLocation],
    outposts: &[attn_protocol::OutpostInfo],
) -> Row {
    Row {
        kind: Kind::Repository,
        path: repository.identity.clone(),
        name: shown_name(repository, needle, recents, outposts),
        host: machine.and_then(|m| m.host.clone()),
        repo_root: None,
        last_seen: repository.last_used.clone(),
        identity: Some(repository.identity.clone()),
    }
}

fn folder_row(r: &RecentLocation) -> Row {
    Row {
        kind: Kind::Recent,
        path: r.path.clone(),
        name: paths::basename(&r.path).to_owned(),
        host: host_of(r),
        repo_root: r.repo_root.clone().filter(|root| !root.is_empty()),
        last_seen: Some(r.last_seen.clone()),
        identity: None,
    }
}

/// Whether the repository has no clone on any machine the home listed.
pub(crate) fn cold(launcher: &Launcher, identity: &str) -> bool {
    launcher
        .repository(identity)
        .is_none_or(|r| r.places.iter().all(|p| p.checkouts.is_empty()))
}

/// Whether `machine` lacks the repository, as far as the home listed it.
pub(crate) fn lacks(
    launcher: &Launcher,
    identity: &str,
    host: Option<&str>,
    state: &State,
) -> bool {
    let outposts = outposts(state);
    launcher.repository(identity).is_none_or(|r| {
        r.places
            .iter()
            .find(|p| spot_of(p, outposts).host.as_deref() == host)
            .is_none_or(|p| p.checkouts.is_empty())
    })
}

/// Asks the home for its repositories, as the launcher opens and after a pin or default clone
/// changed (D25): neither the app nor the home keeps them between opens. When the home names
/// machines still listing their clones, asks once more, waiting for them.
pub(crate) fn read(state: &mut State, which: Which, opening: u64, tx: &mut Tx) {
    ask(state, which, opening, false, tx);
}

fn ask(state: &mut State, which: Which, opening: u64, wait: bool, tx: &mut Tx) {
    let Some(launcher) = this(state, which, opening) else {
        return;
    };
    launcher.repositories_asked += 1;
    let asked = launcher.repositories_asked;
    state.ask(
        |id| RepositoriesReadMessage {
            request_id: id,
            wait: wait.then_some(true),
            ..RepositoriesReadMessage::new()
        },
        move |state, reply, tx| {
            let result: Option<RepositoriesReadResultMessage> = reply.parse();
            let outposts = outposts(state).to_vec();
            let Some(launcher) =
                this(state, which, opening).filter(|launcher| launcher.repositories_asked == asked)
            else {
                return;
            };
            let listing = match result.filter(|r| r.success) {
                Some(result) => {
                    let listing = result.listing.unwrap_or_default();
                    launcher.repositories = Reading::Read {
                        repositories: result.repositories,
                        listing: listing.clone(),
                    };
                    listing
                }
                None if wait => {
                    if let Reading::Read { listing, .. } = &mut launcher.repositories {
                        listing.clear();
                    }
                    Vec::new()
                }
                None => {
                    launcher.repositories = Reading::Failed;
                    Vec::new()
                }
            };
            launcher.highlight = launcher
                .highlight
                .take()
                .map(|h| launcher.successor(h, &outposts));
            if !wait && !listing.is_empty() {
                ask(state, which, opening, true, tx);
            }
            super::enter_when_rows_arrive(state, which, tx);
        },
        tx,
    );
}

impl Launcher {
    /// The row a highlighted folder hands the highlight to once a repository the home listed
    /// holds it: the same place in the list, now a repository.
    fn successor(&self, highlight: RowId, outposts: &[attn_protocol::OutpostInfo]) -> RowId {
        if highlight.kind != Kind::Recent {
            return highlight;
        }
        let holder = self.repositories().iter().find(|r| {
            r.places.iter().any(|p| {
                spot_of(p, outposts).host == highlight.host
                    && p.checkouts.iter().any(|c| c.path == highlight.path)
            })
        });
        match holder {
            Some(repository) => RowId {
                kind: Kind::Repository,
                host: None,
                path: repository.identity.clone(),
            },
            None => highlight,
        }
    }
}

/// The chords that pin and set a default clone: ⌘P and ⌘D on macOS, their Ctrl+Shift pairings
/// elsewhere, as keymap.rs pairs its own.
pub(crate) fn pin_chord() -> &'static str {
    if KeyPlatform::current() == KeyPlatform::Mac {
        "mod+p"
    } else {
        "mod+shift+p"
    }
}

pub(crate) fn default_chord() -> &'static str {
    if KeyPlatform::current() == KeyPlatform::Mac {
        "mod+d"
    } else {
        "mod+shift+d"
    }
}

/// ⌘P on a machine's place: pins the repository there, or unpins it when it is pinned there.
pub(crate) fn toggle_pin(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let (Some(places), Some(spot)) = (
        &launcher.places,
        launcher
            .place_highlighted(state)
            .and_then(|r| r.spot().cloned()),
    ) else {
        return;
    };
    let identity = places.identity.clone();
    let machine = (launcher.pinned_to(&identity) != Some(spot.id.as_str())).then_some(spot.id);
    let opening = launcher.opening;
    state.ask(
        |id| RepositoryPinMessage {
            request_id: id,
            identity,
            machine,
            ..RepositoryPinMessage::new()
        },
        move |state, reply, tx| chosen(state, which, opening, reply.parse(), tx),
        tx,
    );
}

/// ⌘D on a clone: makes it the repository's default on its machine, or clears it when it is.
pub(crate) fn toggle_default(state: &mut State, which: Which, tx: &mut Tx) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let (Some(places), Some(PlaceRow::Clone { spot, path, .. })) =
        (&launcher.places, launcher.place_highlighted(state))
    else {
        return;
    };
    let identity = places.identity.clone();
    let path = (launcher.default_clone(&identity, &spot.id) != Some(path.as_str())).then_some(path);
    let opening = launcher.opening;
    state.ask(
        |id| RepositoryDefaultCloneMessage {
            request_id: id,
            identity,
            machine: spot.id,
            path,
            ..RepositoryDefaultCloneMessage::new()
        },
        move |state, reply, tx| chosen(state, which, opening, reply.parse(), tx),
        tx,
    );
}

fn chosen(
    state: &mut State,
    which: Which,
    opening: u64,
    result: Option<RepositoryChoiceResultMessage>,
    tx: &mut Tx,
) {
    let Some(launcher) = this(state, which, opening) else {
        return;
    };
    match result {
        Some(r) if r.success => read(state, which, opening, tx),
        other => {
            launcher.problem = Some(
                other
                    .and_then(|r| r.error)
                    .filter(|e| !e.is_empty())
                    .unwrap_or_else(|| "The home did not keep that choice".into())
                    .into(),
            );
        }
    }
}
