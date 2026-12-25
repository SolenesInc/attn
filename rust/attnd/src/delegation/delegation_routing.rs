use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::machinename::{self, HOME_NAME, NameError};
use attn_foundation::setting::{self, DELEGATION_ROUTING};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use parking_lot::Mutex;
use serde::Deserialize;

use crate::daemon::{Daemon, Features, refuse_machine_name};

const HERE: &str = "here";
const AUTO: &str = "auto";

/// The machines that share a name of a group.
#[derive(Clone, Debug, Default)]
pub struct MachineGroup {
    /// The name as the first of them has it.
    pub text: String,
    pub hosts: Vec<String>,
}

/// Where a routing sends work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Routing {
    /// The caller's machine.
    Here,
    /// The least busy of all machines.
    Auto,
    One {
        text: String,
        host: String,
    },
    Group {
        text: String,
        hosts: Vec<String>,
    },
}

/// Whether delegation routing gives the name a meaning of its own.
pub fn reserved_routing_name(name: &str) -> bool {
    [HERE, AUTO, HOME_NAME].contains(&to_lower(name.trim()).as_str())
}

pub fn register(f: &mut Features) {
    f.setting_check(&DELEGATION_ROUTING, |d, key, value| async move {
        if value.trim().is_empty() {
            return Ok(());
        }
        let read = d.read_routing(&value).await;
        read.map(|_| ()).map_err(|err| format!("{key}: {err}"))
    });
}

type Picks = Arc<Mutex<BTreeMap<String, i64>>>;

/// The starts that were given to a machine and that no stored delegation or session shows yet.
#[derive(Default)]
pub struct StartPicks {
    /// Held from the count of the starts in flight until the pick is reserved, so that the next pick counts this one.
    picking: tokio::sync::Mutex<()>,
    picks: Picks,
}

/// One start that a machine was picked for. Dropping it ends the reservation.
pub struct StartReservation {
    picks: Picks,
    pub host: String,
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        let mut picks = self.picks.lock();
        if let Some(count) = picks.get_mut(&self.host) {
            *count -= 1;
            if *count <= 0 {
                picks.remove(&self.host);
            }
        }
    }
}

impl StartPicks {
    /// Hands `pick` the starts in flight for each machine, and reserves the machine it returns. A start that is stored and
    /// then released while `stored` reads is counted twice, never missed, because the reservations are read first.
    async fn reserve<T>(
        &self,
        stored: impl Future<Output = BTreeMap<String, i64>>,
        pick: impl FnOnce(&BTreeMap<String, i64>) -> Result<(String, T), String>,
    ) -> Result<(StartReservation, T), String> {
        let _picking = self.picking.lock().await;
        let mut in_flight = self.picks.lock().clone();
        for (host, count) in stored.await {
            *in_flight.entry(host).or_default() += count;
        }
        let (host, with) = pick(&in_flight)?;
        *self.picks.lock().entry(host.clone()).or_default() += 1;
        let picks = self.picks.clone();
        Ok((StartReservation { picks, host }, with))
    }
}

#[derive(Deserialize)]
struct ResolvedHost {
    resolved_host: Option<String>,
}

impl Daemon {
    pub fn routing_on(&self) -> bool {
        self.on(&setting::DELEGATION_ROUTING_ENABLED)
            && self.on(&setting::REPOSITORY_RESOLVER_ENABLED)
    }

    /// The groups by their name in lower case.
    pub async fn machine_groups(&self) -> Result<BTreeMap<String, MachineGroup>, HandlerError> {
        let mut machines = vec![self.store.self_machine().await?];
        machines.extend(self.store.list_outposts().await?);
        let mut groups: BTreeMap<String, MachineGroup> = BTreeMap::new();
        for row in &machines {
            for name in &row.groups {
                let group = groups.entry(to_lower(name)).or_default();
                if group.text.is_empty() {
                    group.text = name.clone();
                }
                group.hosts.push(row.id.clone());
            }
        }
        Ok(groups)
    }

    pub async fn read_routing(&self, text: &str) -> Result<Routing, HandlerError> {
        let text = text.trim();
        match to_lower(text).as_str() {
            HERE => return Ok(Routing::Here),
            AUTO => return Ok(Routing::Auto),
            "" => {
                let why = "name a routing: here, auto, a machine or a group";
                return Err(refuse(REFUSAL_INVALID_INPUT, why).into());
            }
            _ => {}
        }
        let machines = self.machine_names().await?;
        let known = match machinename::read(text, &machines) {
            Ok(named) => {
                let text = match named.name {
                    _ if equal_fold(text, HOME_NAME) => HOME_NAME.into(),
                    name if name.is_empty() => named.id.clone(),
                    name => name,
                };
                return Ok(Routing::One {
                    text,
                    host: named.id,
                });
            }
            Err(NameError::Unknown { names, .. }) => names.join(", "),
            Err(shared) => return Err(refuse_machine_name(&shared)),
        };
        let mut groups = self.machine_groups().await?;
        if let Some(MachineGroup { text, hosts }) = groups.remove(&to_lower(text)) {
            return Ok(Routing::Group { text, hosts });
        }
        let mut names: Vec<String> = groups.into_values().map(|group| group.text).collect();
        names.sort();
        let names = match names.is_empty() {
            true => "none".into(),
            false => names.join(", "),
        };
        let text = quote(text);
        let why = format!("no machine or group {text}; machines: {known}; groups: {names}");
        Err(refuse(REFUSAL_NOT_FOUND, why).into())
    }

    /// The machines among which a start that names only a repository picks. None for all of them.
    pub async fn launcher_pool(&self) -> Option<Vec<String>> {
        if !self.routing_on() {
            return None;
        }
        match self.read_routing(&self.setting(&DELEGATION_ROUTING)).await {
            Ok(Routing::One { host, .. }) => Some(vec![host]),
            Ok(Routing::Group { hosts, .. }) => Some(hosts),
            Ok(Routing::Here | Routing::Auto) | Err(_) => None,
        }
    }

    /// The delegations that have a machine and no session yet, by the machine.
    async fn delegations_in_flight(&self) -> BTreeMap<String, i64> {
        let mut counts = BTreeMap::new();
        let records = self.store.pending_delegation_operations().await;
        let records = records.unwrap_or_else(|err| {
            self.logf(&format!("count delegations in flight: {err}"));
            Vec::new()
        });
        for record in records {
            let target = serde_json::from_str::<ResolvedHost>(&record.request_json);
            let host = target.ok().and_then(|target| target.resolved_host);
            let Some(host) = host.filter(|host| !host.is_empty()) else {
                continue;
            };
            let session = &record.operation.session_id;
            if self.store.session(session).await.is_none() {
                *counts.entry(host).or_default() += 1;
            }
        }
        counts
    }

    /// Picks a machine for a start and reserves it there, in one step. `pick` gets the starts in flight for each machine and
    /// returns the machine, with whatever else the caller wants back. The caller drops the reservation once the start is
    /// stored, or when it is given up.
    pub async fn reserve_start<T>(
        &self,
        pick: impl FnOnce(&BTreeMap<String, i64>) -> Result<(String, T), String>,
    ) -> Result<(StartReservation, T), String> {
        let stored = self.delegations_in_flight();
        self.delegation.start_picks.reserve(stored, pick).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(of: &[(&str, i64)]) -> BTreeMap<String, i64> {
        of.iter()
            .map(|(host, count)| (host.to_string(), *count))
            .collect()
    }

    #[tokio::test]
    async fn a_pick_counts_the_stored_starts_and_the_reservations_that_still_stand() {
        let starts = StartPicks::default();
        let on = |host: &'static str| {
            move |seen: &BTreeMap<String, i64>| Ok((host.to_string(), seen.clone()))
        };
        let none = || async { BTreeMap::new() };

        let (first, seen) = starts.reserve(none(), on("a")).await.unwrap();
        assert_eq!((first.host.as_str(), seen), ("a", counts(&[])));
        let stored = async { counts(&[("a", 1), ("b", 2)]) };
        let (second, seen) = starts.reserve(stored, on("a")).await.unwrap();
        assert_eq!(seen, counts(&[("a", 2), ("b", 2)]));

        drop(first);
        let refused = starts.reserve(none(), |seen| {
            assert_eq!(seen, &counts(&[("a", 1)]));
            Err::<(String, ()), _>("no machine".to_string())
        });
        assert_eq!(refused.await.err().as_deref(), Some("no machine"));
        drop(second);
        let (_, seen) = starts.reserve(none(), on("b")).await.unwrap();
        assert_eq!(seen, counts(&[]));
    }

    #[tokio::test]
    async fn a_start_that_is_stored_and_released_during_the_count_is_still_counted() {
        let starts = StartPicks::default();
        let on = |host: &'static str| {
            move |seen: &BTreeMap<String, i64>| Ok((host.to_string(), seen.clone()))
        };
        let none = async { BTreeMap::new() };
        let (first, _) = starts.reserve(none, on("a")).await.unwrap();
        let read_before_it_was_stored = async {
            drop(first);
            BTreeMap::new()
        };
        let (_, seen) = starts
            .reserve(read_before_it_was_stored, on("b"))
            .await
            .unwrap();
        assert_eq!(seen, counts(&[("a", 1)]));
    }

    #[tokio::test]
    async fn picks_at_the_same_moment_count_each_other() {
        let starts = StartPicks::default();
        let least_busy = |seen: &BTreeMap<String, i64>| {
            let busy = |host: &str| seen.get(host).copied().unwrap_or_default();
            let host = if busy("a") <= busy("b") { "a" } else { "b" };
            Ok((host.to_string(), ()))
        };
        let slow = || async {
            tokio::task::yield_now().await;
            BTreeMap::new()
        };
        let (one, two) = tokio::join!(
            starts.reserve(slow(), least_busy),
            starts.reserve(slow(), least_busy)
        );
        let (one, two) = (one.unwrap().0, two.unwrap().0);
        assert_eq!((one.host.as_str(), two.host.as_str()), ("a", "b"));
    }
}
