use std::cmp::Reverse;
use std::collections::HashMap;

use attn_git::git::{Identity, OwnerName, parse_identity};
use attn_protocol::{MachineReading, RecentLocation, Repository, RepositoryPlace};
use attn_store::RepositoryChoice;

use super::repository_resolve::{Scans, Uses, identities_of, opened_clone, recent_repositories};

/// The machine that the repository is pinned to.
pub fn pin_of(choices: &[RepositoryChoice], id: &Identity) -> Option<String> {
    let id = id.to_string();
    let pin = choices
        .iter()
        .find(|choice| choice.pinned && choice.identity == id);
    pin.map(|choice| choice.host.clone())
}

/// The machines that some repository of this owner and name is pinned to, on any forge.
pub fn pin_hosts_of(choices: &[RepositoryChoice], short: &OwnerName) -> Vec<String> {
    let named = choices.iter().filter(|choice| {
        let id = parse_identity(&choice.identity).ok();
        choice.pinned && id.is_some_and(|id| id.owner == short.owner && id.name == short.name)
    });
    let mut hosts: Vec<String> = named.map(|choice| choice.host.clone()).collect();
    hosts.sort();
    hosts.dedup();
    hosts
}

pub fn default_clone_of(choices: &[RepositoryChoice], id: &Identity, host: &str) -> String {
    let id = id.to_string();
    let mut choices = choices.iter();
    let choice = choices.find(|choice| choice.identity == id && choice.host == host);
    choice.map_or_else(String::new, |choice| choice.default_clone.clone())
}

/// Every repository that a machine has or that the user chose something for, the last used first. `locations` holds the
/// recent locations of each machine, and `unanswered` says why a machine's clones are not here.
pub fn list_repositories(
    readings: &[MachineReading],
    choices: &[RepositoryChoice],
    scans: &Scans,
    locations: &HashMap<String, Vec<RecentLocation>>,
    unanswered: &dyn Fn(&MachineReading) -> Option<String>,
) -> Vec<Repository> {
    let mut last_used: HashMap<(&str, &str), &str> = HashMap::new();
    for (host, locations) in locations {
        for location in locations {
            let root = location.repo_root.as_deref().unwrap_or_default();
            for path in [&location.path[..], root] {
                if !path.is_empty() {
                    let last = last_used.entry((host, path)).or_default();
                    *last = (*last).max(&location.last_seen);
                }
            }
        }
    }

    let mut repositories: HashMap<Identity, Repository> = HashMap::new();
    let nowhere = |id: &Identity| Repository {
        identity: id.to_string(),
        name: id.name.clone(),
        places: readings
            .iter()
            .map(|reading| RepositoryPlace {
                machine: reading.id.clone(),
                name: reading.name.clone(),
                reach: reading.reach.clone(),
                unanswered: unanswered(reading),
                ..RepositoryPlace::default()
            })
            .collect(),
        ..Repository::default()
    };
    for (host, scan) in scans {
        for checkout in &scan.checkouts {
            for id in identities_of(checkout) {
                let repository = repositories.entry(id);
                let repository = repository.or_insert_with_key(nowhere);
                if let Some(place) = place_on(repository, host) {
                    place.checkouts.push(checkout.clone());
                }
                let used = last_used.get(&(&host[..], &checkout.path[..]));
                let used = used.copied().unwrap_or_default();
                if used > repository.last_used.as_deref().unwrap_or_default() {
                    repository.last_used = Some(used.to_string());
                }
            }
        }
    }
    for choice in choices {
        let Ok(id) = parse_identity(&choice.identity) else {
            continue;
        };
        let repository = repositories.entry(id).or_insert_with_key(nowhere);
        if choice.pinned {
            repository.pinned_to = Some(choice.host.clone());
        }
        if !choice.default_clone.is_empty()
            && let Some(place) = place_on(repository, &choice.host)
        {
            place.default_clone = Some(choice.default_clone.clone());
        }
    }
    let uses = locations.iter();
    let uses: HashMap<&str, Uses> = uses
        .map(|(host, locations)| (&host[..], recent_repositories(locations).1))
        .collect();
    let none = Uses::new();
    for (id, repository) in &mut repositories {
        for place in &mut repository.places {
            let uses = uses.get(&place.machine[..]).unwrap_or(&none);
            let default_clone = place.default_clone.as_deref().unwrap_or_default();
            let opened = opened_clone(id, &place.checkouts, default_clone, uses);
            place.opens = opened.map(|(path, _)| path);
        }
    }
    let mut listed: Vec<Repository> = repositories.into_values().collect();
    listed.sort_by(|a, b| {
        let key = |of: &Repository| Reverse(of.last_used.clone());
        key(a)
            .cmp(&key(b))
            .then_with(|| a.identity.cmp(&b.identity))
    });
    listed
}

fn place_on<'a>(repository: &'a mut Repository, host: &str) -> Option<&'a mut RepositoryPlace> {
    let mut places = repository.places.iter_mut();
    places.find(|place| place.machine == host)
}
