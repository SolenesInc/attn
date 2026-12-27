//! Where a repository is on the machines, from what each of them listed.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use attn_protocol::{RecentLocation, RepositoryCheckout, RepositoryPlacement, RepositoryScan};
use attn_rt::golang::filepath::{dir, join};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use serde::Deserialize;

use crate::git::{Identity, OwnerName, parse_remote};

const DEFAULT_FORGE: &str = "github.com";

/// What the machines listed, by the id of the machine.
pub type Scans = BTreeMap<String, RepositoryScan>;

/// A repository, and the machines that were asked for it so far.
#[derive(Clone)]
pub struct FoundRepository {
    pub identity: Identity,
    pub scans: Scans,
}

/// How often each checkout of a machine was opened.
pub type Uses = HashMap<String, i64>;

/// Folders of recent locations, the newest first, and how often each was used.
pub fn recent_repositories(locations: &[RecentLocation]) -> (Vec<String>, Uses) {
    let (mut paths, mut uses) = (Vec::new(), Uses::new());
    for location in locations {
        let root = location.repo_root.as_ref().filter(|root| !root.is_empty());
        let root = root.unwrap_or(&location.path);
        let used = uses.entry(root.clone()).or_insert_with(|| {
            paths.push(root.clone());
            0
        });
        *used += location.use_count;
    }
    (paths, uses)
}

pub fn is_clone(checkout: &RepositoryCheckout) -> bool {
    checkout.main_repo.is_none()
}

pub fn identities_of(checkout: &RepositoryCheckout) -> Vec<Identity> {
    let mut held = Vec::new();
    let others = checkout.other_remotes.iter().flatten();
    for remote in std::iter::once(&checkout.origin).chain(others) {
        if let Some(id) = parse_remote(remote).filter(|id| !held.contains(id)) {
            held.push(id);
        }
    }
    held
}

pub fn holds_as_origin(checkout: &RepositoryCheckout, id: &Identity) -> bool {
    parse_remote(&checkout.origin).as_ref() == Some(id)
}

/// The clones and worktrees whose remotes name the repository.
pub fn checkouts_of(scan: &RepositoryScan, id: &Identity) -> Vec<RepositoryCheckout> {
    let named = scan.checkouts.iter();
    let named = named.filter(|checkout| identities_of(checkout).contains(id));
    named.cloned().collect()
}

pub fn clones_among(checkouts: &[RepositoryCheckout]) -> Vec<&str> {
    let clones = checkouts.iter().filter(|checkout| is_clone(checkout));
    clones.map(|clone| &clone.path[..]).collect()
}

/// The clone that opens for a repository, and why.
pub fn opened_clone(
    id: &Identity,
    checkouts: &[RepositoryCheckout],
    default_clone: &str,
    uses: &Uses,
) -> Option<(String, String)> {
    let is_default = |checkout: &RepositoryCheckout| checkout.path == default_clone;
    if !default_clone.is_empty() && checkouts.iter().any(is_default) {
        return Some((default_clone.to_string(), "the default clone".to_string()));
    }
    let own = checkouts.iter();
    let own: Vec<&str> = own
        .filter(|checkout| is_clone(checkout) && holds_as_origin(checkout, id))
        .map(|clone| &clone.path[..])
        .collect();
    let (among, why) = match own.len() {
        0 => (clones_among(checkouts), format!("its remote names {id}")),
        1 => (own, "the only clone".to_string()),
        count => (own, format!("the most used of {count} clones")),
    };
    Some((most_used(&among, checkouts, uses)?.to_string(), why))
}

/// The clone that was opened most, itself or through its worktrees.
pub fn most_used<'a>(
    paths: &[&'a str],
    checkouts: &[RepositoryCheckout],
    uses: &Uses,
) -> Option<&'a str> {
    let used = |path: &str| uses.get(path).copied().unwrap_or_default();
    let use_of = |path: &str| {
        let worktrees = checkouts.iter();
        let worktrees = worktrees.filter(|checkout| checkout.main_repo.as_deref() == Some(path));
        used(path) + worktrees.map(|worktree| used(&worktree.path)).sum::<i64>()
    };
    let paths = paths.iter().copied();
    paths.min_by_key(|path| (Reverse(use_of(path)), path.len(), *path))
}

/// Where a new clone goes, and why: next to most clones of the same owner.
pub fn landing_folder(scan: &RepositoryScan, id: &Identity) -> (String, String) {
    let mut parents: BTreeMap<String, usize> = BTreeMap::new();
    for clone in scan.checkouts.iter().filter(|checkout| is_clone(checkout)) {
        let origin = parse_remote(&clone.origin);
        if origin.is_some_and(|found| found.host == id.host && found.owner == id.owner) {
            *parents.entry(dir(&clone.path)).or_default() += 1;
        }
    }
    let most = parents
        .iter()
        .min_by_key(|(parent, count)| (Reverse(**count), parent.len()));
    match most {
        Some((parent, _)) => {
            let rule = format!("cloned next to {}/{}'s clones", id.host, id.owner);
            (join(&[parent, &id.name]), rule)
        }
        None => {
            let rule = "cloned into projects_directory".to_string();
            (join(&[&scan.projects_directory, &id.name]), rule)
        }
    }
}

/// How most clones of the forge name it, such as "git@github.com:". None when there is none.
pub fn transport_prefix(scan: &RepositoryScan, forge: &str) -> Option<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for clone in scan.checkouts.iter().filter(|checkout| is_clone(checkout)) {
        if parse_remote(&clone.origin).is_some_and(|id| id.host == forge)
            && let Some(prefix) = origin_prefix(&clone.origin)
        {
            *counts.entry(prefix).or_default() += 1;
        }
    }
    let most = counts.into_iter().min_by_key(|(_, count)| Reverse(*count));
    most.map(|(prefix, _)| prefix.to_string())
}

fn origin_prefix(origin: &str) -> Option<&str> {
    let origin = origin.trim().trim_end_matches('/');
    let origin = origin.strip_suffix(".git").unwrap_or(origin);
    let (owner, _) = origin.rsplit_once('/')?;
    let end = owner.rfind(['/', ':'])? + 1;
    Some(&origin[..end])
}

pub fn clone_url(prefix: Option<String>, id: &Identity) -> String {
    let prefix = prefix.unwrap_or_else(|| format!("https://{}/", id.host));
    format!("{prefix}{}/{}.git", id.owner, id.name)
}

/// The repository that owner/name means on the machines: one that a clone has as its origin, else one that another remote
/// names, else the one on github.com.
pub fn identify_short(
    short: &OwnerName,
    scans: &Scans,
    name_of: &dyn Fn(&str) -> String,
) -> Result<Identity, String> {
    let mut origins: BTreeMap<Identity, BTreeSet<String>> = BTreeMap::new();
    let mut others: BTreeMap<Identity, BTreeSet<String>> = BTreeMap::new();
    for (host, scan) in scans {
        for checkout in &scan.checkouts {
            for id in identities_of(checkout) {
                if id.owner != short.owner || id.name != short.name {
                    continue;
                }
                let matches = match holds_as_origin(checkout, &id) {
                    true => &mut origins,
                    false => &mut others,
                };
                matches.entry(id).or_default().insert(name_of(host));
            }
        }
    }
    let mut matches = if origins.is_empty() { others } else { origins };
    if matches.len() > 1 {
        let mut names: Vec<String> = matches.keys().map(Identity::to_string).collect();
        names.sort();
        let holders: BTreeSet<String> = matches.into_values().flatten().collect();
        let holders: Vec<String> = holders.into_iter().collect();
        return Err(format!(
            "{}/{} matches {} repositories on {}. Name one in full: {}",
            short.owner,
            short.name,
            names.len(),
            holders.join(" and "),
            names.join(", ")
        ));
    }
    let only = matches.pop_first().map(|(id, _)| id);
    Ok(only.unwrap_or_else(|| Identity {
        host: DEFAULT_FORGE.into(),
        owner: short.owner.clone(),
        name: short.name.clone(),
    }))
}

/// The refusal of a name without its owner, with the clones that it could mean. None when no machine has one.
pub fn bare_name_refusal(
    bare: &str,
    scans: &Scans,
    name_of: &dyn Fn(&str) -> String,
) -> Option<String> {
    let mut places: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (host, scan) in scans {
        for clone in scan.checkouts.iter().filter(|checkout| is_clone(checkout)) {
            for id in identities_of(clone).iter().filter(|id| id.name == bare) {
                let place = format!("{}:{}", name_of(host), clone.path);
                places.entry(id.to_string()).or_default().push(place);
            }
        }
    }
    if places.is_empty() {
        return None;
    }
    let candidates = places.iter();
    let candidates = candidates.map(|(id, places)| format!("{id} ({})", places.join(", ")));
    let candidates = candidates.collect::<Vec<_>>().join(", ");
    let bare = quote(bare);
    Some(format!("{bare} names no owner; pass one of {candidates}"))
}

/// The checkout of the repository that is on the machine already, and why it is the one. None when it has none.
pub fn place_in_scan(
    scan: &RepositoryScan,
    id: &Identity,
    host: &str,
    reuse_branch: &str,
    default_clone: &str,
    uses: &Uses,
) -> Option<RepositoryPlacement> {
    let checkouts = checkouts_of(scan, id);
    let placed = |path: String, rule: String| {
        let others = clones_among(&checkouts).into_iter();
        let others = others.filter(|clone| *clone != path).map(str::to_string);
        RepositoryPlacement {
            identity: id.to_string(),
            host: host.to_string(),
            others: others.collect(),
            path,
            rule,
            ..RepositoryPlacement::default()
        }
    };
    if !reuse_branch.is_empty() {
        let on_branch = checkouts.iter();
        let on_branch = on_branch.filter(|checkout| checkout.branch == reuse_branch);
        let on_branch: Vec<&str> = on_branch.map(|checkout| &checkout.path[..]).collect();
        if let Some(path) = most_used(&on_branch, &checkouts, uses) {
            let rule = format!("it has {reuse_branch} checked out");
            return Some(placed(path.to_string(), rule));
        }
    }
    let (path, rule) = opened_clone(id, &checkouts, default_clone, uses)?;
    Some(placed(path, rule))
}

/// The question to a forge for what the clones on it are called now.
pub struct RenameQuestion {
    /// Each repository that a clone has as its origin, with the last of its clones.
    held: Vec<(Identity, String)>,
}

#[derive(Deserialize)]
struct RenameAnswer {
    data: Option<HashMap<String, Option<RepositoryNow>>>,
}

#[derive(Deserialize)]
struct RepositoryNow {
    #[serde(default, rename = "nameWithOwner")]
    name_with_owner: Option<String>,
}

impl RenameQuestion {
    /// None when no clone comes from the forge.
    pub fn about(scan: &RepositoryScan, forge: &str) -> Option<RenameQuestion> {
        let mut held: Vec<(Identity, String)> = Vec::new();
        for clone in scan.checkouts.iter().filter(|checkout| is_clone(checkout)) {
            let Some(id) = parse_remote(&clone.origin).filter(|id| id.host == forge) else {
                continue;
            };
            match held.iter_mut().find(|(known, _)| *known == id) {
                Some((_, path)) => path.clone_from(&clone.path),
                None => held.push((id, clone.path.clone())),
            }
        }
        (!held.is_empty()).then_some(RenameQuestion { held })
    }

    pub fn query(&self) -> String {
        let asked = self.held.iter().enumerate().map(|(i, (id, _))| {
            let (owner, name) = (quote(&id.owner), quote(&id.name));
            format!(" r{i}: repository(owner: {owner}, name: {name}) {{ nameWithOwner }}")
        });
        format!("query {{{} }}", asked.collect::<String>())
    }

    /// The clone whose origin the forge now calls by this name, and what its origin still says.
    pub fn renamed_to(
        self,
        id: &Identity,
        answer: &[u8],
    ) -> serde_json::Result<Option<(String, Identity)>> {
        let answer: RenameAnswer = serde_json::from_slice(answer)?;
        let data = answer.data.unwrap_or_default();
        let want = to_lower(&format!("{}/{}", id.owner, id.name));
        let now = |i: usize| {
            data.get(&format!("r{i}"))?
                .as_ref()?
                .name_with_owner
                .as_ref()
        };
        let mut held = self.held.into_iter().enumerate();
        let renamed = held.find(|(i, _)| now(*i).is_some_and(|now| to_lower(now) == want));
        Ok(renamed.map(|(_, (was, path))| (path, was)))
    }
}

/// Why a clone failed, with the other machines that have the repository.
pub fn clone_refusal(
    failure: &str,
    url: &str,
    found: &FoundRepository,
    host: &str,
    name_of: &dyn Fn(&str) -> String,
) -> String {
    let name = name_of(host);
    let failure = failure.replace("on this machine", &format!("on {name}"));
    let mut message = format!("cloning {url} on {name} failed: {failure}");
    let holders = found.scans.iter().filter(|(other, scan)| {
        *other != host && !clones_among(&checkouts_of(scan, &found.identity)).is_empty()
    });
    let holders: Vec<String> = holders.map(|(other, _)| name_of(other)).collect();
    if let Some(first) = holders.first() {
        let all = holders.join(" and ");
        message += &format!(". It is cloned on {all}: pass --host {first}");
    }
    message
}

#[cfg(test)]
mod tests {
    use crate::git::parse_identity;

    use super::*;

    #[derive(Deserialize)]
    struct Values {
        placements: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        identity: String,
        #[serde(default)]
        default_clone: String,
        #[serde(default)]
        uses: Uses,
        scan: RepositoryScan,
        opened: [String; 2],
        landing: [String; 2],
        transport: String,
    }

    #[test]
    fn repositories_are_placed_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../testdata/repositories.json")).unwrap();
        for (i, case) in values.placements.into_iter().enumerate() {
            let id = parse_identity(&case.identity).unwrap();
            let checkouts = checkouts_of(&case.scan, &id);
            let opened = opened_clone(&id, &checkouts, &case.default_clone, &case.uses);
            assert_eq!(
                <[String; 2]>::from(opened.unwrap_or_default()),
                case.opened,
                "{i}"
            );
            let landing = landing_folder(&case.scan, &id);
            assert_eq!(<[String; 2]>::from(landing), case.landing, "{i}");
            let transport = transport_prefix(&case.scan, &id.host).unwrap_or_default();
            assert_eq!(transport, case.transport, "{i}");
        }
    }

    fn scan_of(path: &str, origin: &str) -> RepositoryScan {
        RepositoryScan {
            checkouts: vec![RepositoryCheckout {
                path: path.into(),
                origin: origin.into(),
                ..RepositoryCheckout::default()
            }],
            ..RepositoryScan::default()
        }
    }

    #[test]
    fn a_clone_is_found_by_what_the_forge_calls_it_now() {
        let id = parse_identity("github.com/o/new").unwrap();
        let ask = || RenameQuestion::about(&scan_of("/p/r", "git@github.com:o/old.git"), &id.host);
        let query = r#"query { r0: repository(owner: "o", name: "old") { nameWithOwner } }"#;
        assert_eq!(ask().unwrap().query(), query);
        let told = |answer: &str| ask().unwrap().renamed_to(&id, answer.as_bytes()).unwrap();
        let was = parse_identity("github.com/o/old").unwrap();
        let renamed = told(r#"{"data":{"r0":{"nameWithOwner":"O/New"}}}"#);
        assert_eq!(renamed, Some(("/p/r".to_string(), was)));
        assert_eq!(told(r#"{"data":{"r0":null},"errors":[]}"#), None);
        assert_eq!(told(r#"{"data":null}"#), None);
        assert!(RenameQuestion::about(&scan_of("/p/r", "/not/a/forge"), &id.host).is_none());
    }
}
