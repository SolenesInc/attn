use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_git::git::{Identity, OwnerName, RepoArg, parse_identity, parse_repo_arg};
use attn_protocol::{
    MachineReading, RecentLocation, RepositoriesReadMessage, RepositoriesReadResultMessage,
    Repository, RepositoryChoiceResultMessage, RepositoryDefaultCloneMessage, RepositoryPinMessage,
    RepositoryPlace,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone};
use attn_store::RepositoryChoice;

use super::machine_pick::{ROUTED_PICK_TIMER, ROUTED_PICK_WITHIN};
use super::repository_resolve::{Scans, Uses, identities_of, opened_clone, recent_repositories};
use crate::daemon::{Daemon, Features};
use crate::machines::awaited::unanswered_reason;

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.app(
        Daemon::answer_repositories_read,
        Beside,
        everyone("discovered repositories on disk are machine-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_repository_pin,
        Holds,
        everyone("repository pin preferences are home-wide"),
        Recovery::Served,
        Rules::default(),
    );
    c.app(
        Daemon::answer_repository_default_clone,
        Holds,
        everyone("repository default clone choices are home-wide"),
        Recovery::Served,
        Rules::default(),
    );
}

fn choice_result(
    request_id: String,
    chosen: Result<(), HandlerError>,
) -> RepositoryChoiceResultMessage {
    RepositoryChoiceResultMessage {
        request_id,
        success: chosen.is_ok(),
        error: chosen.err().map(|err| err.to_string()),
        ..RepositoryChoiceResultMessage::new()
    }
}

impl Daemon {
    async fn answer_repository_pin(self: Arc<Self>, from: From<Self>, m: RepositoryPinMessage) {
        let pinned = self.pin_repository(&m).await;
        self.send_to_client(&from.client, &choice_result(m.request_id, pinned));
    }

    async fn pin_repository(&self, m: &RepositoryPinMessage) -> Result<(), HandlerError> {
        self.require_repository_resolver()?;
        let id = parse_identity(&m.identity)?.to_string();
        let host = match m.machine.as_deref().unwrap_or_default().trim() {
            "" => String::new(),
            name => self.read_machine(name).await?.id().to_string(),
        };
        Ok(self.store.pin_repository(&id, &host).await?)
    }

    async fn answer_repository_default_clone(
        self: Arc<Self>,
        from: From<Self>,
        m: RepositoryDefaultCloneMessage,
    ) {
        let chosen = self.choose_default_clone(&m).await;
        self.send_to_client(&from.client, &choice_result(m.request_id, chosen));
    }

    async fn choose_default_clone(
        &self,
        m: &RepositoryDefaultCloneMessage,
    ) -> Result<(), HandlerError> {
        self.require_repository_resolver()?;
        let id = parse_identity(&m.identity)?.to_string();
        let machine = self.read_machine(&m.machine).await?;
        let path = m.path.as_deref().unwrap_or_default().trim();
        let set = self
            .store
            .set_repository_default_clone(&id, machine.id(), path);
        Ok(set.await?)
    }

    async fn answer_repositories_read(
        self: Arc<Self>,
        from: From<Self>,
        m: RepositoriesReadMessage,
    ) {
        let read = self.read_repositories(m.wait.unwrap_or_default()).await;
        let mut result = RepositoriesReadResultMessage {
            request_id: m.request_id,
            success: read.is_ok(),
            ..RepositoriesReadResultMessage::new()
        };
        match read {
            Ok((repositories, listing)) => {
                result.repositories = repositories;
                result.listing = Some(listing).filter(|names| !names.is_empty());
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }

    /// Every repository that a machine has or the user chose something for, and the names of the machines that still
    /// list theirs.
    async fn read_repositories(
        self: &Arc<Self>,
        wait: bool,
    ) -> Result<(Vec<Repository>, Vec<String>), HandlerError> {
        self.require_repository_resolver()?;
        let readings = self.machine_readings().await?;
        let choices = self.store.repository_choices().await?;
        let (ctx, _limit) = match wait {
            true => self.life.ctx().with_cancel(),
            false => {
                let ctx = self.life.ctx();
                self.clock
                    .with_timeout(ctx, ROUTED_PICK_TIMER, ROUTED_PICK_WITHIN)
            }
        };
        let (answers, listing) = self.scan_answering(&ctx, &readings).await;
        let still = |reading: &MachineReading| listing.contains(&reading.id);
        let names = readings.iter().filter(|reading| still(reading));
        let names = names.map(|reading| reading.name.clone()).collect();
        let (mut scans, mut failures) = (Scans::new(), HashMap::new());
        for (host, answer) in answers {
            match answer {
                Ok(scan) => {
                    scans.insert(host, scan);
                }
                Err(err) => {
                    failures.insert(host, err);
                }
            }
        }
        let unanswered = |reading: &MachineReading| {
            if scans.contains_key(&reading.id) {
                return None;
            }
            if still(reading) {
                return Some("still listing its clones".to_string());
            }
            let failure = || failures.get(&reading.id).map(|err| &err[..]);
            let why = unanswered_reason(&reading.reach).or_else(failure);
            Some(why.unwrap_or("its clones could not be listed").into())
        };
        let locations = self.recent_locations_by_host().await;
        let repositories = list_repositories(&readings, &choices, &scans, &locations, &unanswered);
        Ok((repositories, names))
    }
}

/// The repository that a delegation names, and where it goes.
pub struct NamedRepository {
    pub identity: String,
    pub host: String,
    pub pinned: bool,
}

impl Daemon {
    /// Reads the repository that a delegation names. It goes to `host`, or to the machine that the repository is pinned to
    /// unless the caller named the host: `explicit`.
    pub async fn delegation_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        text: &str,
        host: &str,
        explicit: bool,
    ) -> Result<NamedRepository, HandlerError> {
        let on_host = [host.to_string()];
        let arg = match parse_repo_arg(text) {
            Ok(arg) if !explicit => arg,
            _ => {
                let found = self.identify_repository(ctx, text, &on_host).await?;
                return Ok(NamedRepository {
                    identity: found.identity.to_string(),
                    host: host.into(),
                    pinned: false,
                });
            }
        };
        let (identity, in_full) = match arg {
            RepoArg::Identity(identity) => (identity, true),
            RepoArg::Short(short) => {
                let pinned = pin_hosts_of(&self.store.repository_choices().await?, &short);
                let pinned = pinned.into_iter().filter(|pin| pin != host);
                let hosts: Vec<String> = on_host.into_iter().chain(pinned).collect();
                let found = self.identify_repository(ctx, text, &hosts).await?;
                (found.identity, false)
            }
        };
        let pin = pin_of(&self.store.repository_choices().await?, &identity);
        let to = match &pin {
            Some(pin) => self.resolve_caller_host("", Some(pin)).await?,
            None => host.into(),
        };
        if in_full {
            let on = std::slice::from_ref(&to);
            self.identify_repository(ctx, text, on).await?;
        }
        Ok(NamedRepository {
            identity: identity.to_string(),
            host: to,
            pinned: pin.is_some(),
        })
    }
}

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
