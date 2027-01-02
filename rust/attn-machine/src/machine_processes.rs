//! The processes of a machine, under what they run for.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::{
    MachineProcess, MachineProcessGroup, MachineProcessOwner, MachineProcessOwnerKind,
    MachineProcessSort, MachineProcesses, MachineProcessesMessage,
};
use attn_rt::golang::{self, text::to_lower};

use crate::machinevitals::{Process, ProcessTable};

// One page, where Linux cut /proc/<pid>/cmdline before 4.2. A cargo build on oma listed commands of up to 46 KB, which made
// 20 rows 280 KB (s-zgpzmf, 2026-12-05).
const LONGEST_COMMAND: usize = 4096;

/// Two processes are in one group when they have the same owner, not an equal one.
pub type Owner = Arc<MachineProcessOwner>;

pub fn attn_owner() -> Owner {
    Arc::new(MachineProcessOwner {
        id: None,
        kind: MachineProcessOwnerKind::Attn,
        name: "attn".into(),
        ..MachineProcessOwner::default()
    })
}

#[derive(Default)]
struct Group {
    group: MachineProcessGroup,
    rank: f64,
}

pub fn arrange(
    table: &ProcessTable,
    roots: &HashMap<i32, Owner>,
    msg: &MachineProcessesMessage,
) -> MachineProcesses {
    let owners = owners(table.processes.iter().map(|p| (p.pid, p.parent)), roots);
    let rank = |p: &Process| match (p.unreadable, &msg.sort) {
        (true, _) => -1.0,
        (false, MachineProcessSort::Memory) => p.memory as f64,
        (false, _) => p.cpu_cores + p.ended_cores,
    };
    let filter = filter_of(msg);
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of: HashMap<Option<*const MachineProcessOwner>, usize> = HashMap::new();
    let mut kept: Vec<(Cow<'_, Process>, usize)> = Vec::new();
    for p in &table.processes {
        let owner = owners.get(&p.pid);
        let whole_owner =
            filter.is_empty() || owner.is_some_and(|owner| contains(&owner.name, &filter));
        if !whole_owner && !contains(&p.name, &filter) && !contains(&p.command, &filter) {
            continue;
        }
        let p = match whole_owner {
            true => Cow::Borrowed(p),
            false => Cow::Owned(Process {
                ended_cores: 0.0,
                ..p.clone()
            }),
        };
        let at = *group_of.entry(owner.map(Arc::as_ptr)).or_insert_with(|| {
            let mut new = Group::default();
            new.group.owner = owner.map(|owner| (**owner).clone());
            groups.push(new);
            groups.len() - 1
        });
        let g = &mut groups[at];
        g.group.count += 1;
        if !p.unreadable {
            g.group.cpu_cores += p.cpu_cores;
            g.group.memory += p.memory as i64;
            g.rank += rank(&p);
        }
        add_ended(&mut g.group, p.ended_cores);
        kept.push((p, at));
    }
    kept.sort_by(|(a, _), (b, _)| descending(rank(a), rank(b)).then(a.pid.cmp(&b.pid)));
    let total = kept.len();
    let mut room = Room::new(msg);
    for (p, at) in kept {
        if !room.takes(groups[at].group.owner.as_ref()) {
            continue;
        }
        groups[at].group.processes.push(MachineProcess {
            command: short_command(&p.command),
            cpu_cores: (!p.unreadable).then_some(p.cpu_cores),
            memory: (!p.unreadable).then_some(p.memory as i64),
            name: p.name.clone(),
            pid: p.pid.into(),
            started_at: golang::rfc3339_nano(p.started),
            user: p.user.clone(),
        });
    }
    MachineProcesses {
        cpu_window_ms: table.window.as_millis() as i64,
        groups: in_order(groups),
        total: total as i64,
        memory_limits: None,
    }
}

/// What each process runs for: the nearest of itself and its parents that is a root.
pub fn owners<O: Clone>(
    parents: impl Iterator<Item = (i32, i32)>,
    roots: &HashMap<i32, O>,
) -> HashMap<i32, O> {
    let parents: HashMap<i32, i32> = parents.collect();
    let mut found: HashMap<i32, Option<O>> = HashMap::new();
    for pid in parents.keys().copied() {
        let mut climbed = Vec::new();
        let mut at = pid;
        let owner = loop {
            if let Some(owner) = roots.get(&at) {
                break Some(owner.clone());
            }
            if let Some(owner) = found.get(&at) {
                break owner.clone();
            }
            match parents.get(&at) {
                Some(&up) if up > 0 => {
                    // Until the climb ends, nobody owns it. That also ends a climb in a circle.
                    found.insert(at, None);
                    climbed.push(at);
                    at = up;
                }
                _ => break None,
            }
        };
        found.extend(climbed.into_iter().map(|pid| (pid, owner.clone())));
        if let Some(owner) = roots.get(&pid) {
            found.insert(pid, Some(owner.clone()));
        }
    }
    found
        .into_iter()
        .filter_map(|(pid, owner)| Some((pid, owner?)))
        .collect()
}

/// What a profile may see of the processes of another machine. `foreign` says of each group whether another profile owns it.
pub fn redact(
    mut processes: MachineProcesses,
    foreign: &[bool],
    msg: &MachineProcessesMessage,
) -> MachineProcesses {
    if processes.groups.is_empty() {
        return processes;
    }
    let filter = filter_of(msg);
    if !filter.is_empty() {
        return filter_redacted(processes, foreign, msg, &filter);
    }
    let mut groups: Vec<MachineProcessGroup> = Vec::with_capacity(processes.groups.len());
    let mut attn: Option<usize> = None;
    for (mut g, &foreign) in processes.groups.into_iter().zip(foreign) {
        if foreign || is_attn(g.owner.as_ref()) {
            if let Some(at) = attn {
                merge(&mut groups[at], g);
                continue;
            }
            attn = Some(groups.len());
            if foreign {
                g.owner = Some((*attn_owner()).clone());
            }
        }
        groups.push(g);
    }
    if let Some(at) = attn {
        let g = &mut groups[at];
        g.processes.sort_by(|a, b| by_rank(a, b, msg));
        if msg.each.is_some() {
            let mut room = Room::new(msg);
            g.processes.retain(|_| room.takes(g.owner.as_ref()));
        }
    }
    let rank = |g: &MachineProcessGroup| match msg.sort {
        MachineProcessSort::Memory => g.memory as f64,
        _ => g.cpu_cores,
    };
    groups.sort_by(|a, b| descending(rank(a), rank(b)).then(first_pid(a).cmp(&first_pid(b))));
    processes.groups = groups;
    processes
}

/// The filter of a profile must not tell what the owners of another are called, so it runs here, after they are hidden.
fn filter_redacted(
    processes: MachineProcesses,
    foreign: &[bool],
    msg: &MachineProcessesMessage,
    filter: &str,
) -> MachineProcesses {
    let mut groups: Vec<Group> = Vec::new();
    let mut attn: Option<usize> = None;
    let mut kept: Vec<(MachineProcess, usize)> = Vec::new();
    for (g, &foreign) in processes.groups.into_iter().zip(foreign) {
        let runs_for_attn = foreign || is_attn(g.owner.as_ref());
        let owner = if foreign {
            Some((*attn_owner()).clone())
        } else {
            g.owner
        };
        let owner_matches = owner.as_ref().is_some_and(|o| contains(&o.name, filter));
        let mut into = attn.filter(|_| runs_for_attn);
        let ended = g.ended_cpu_cores.unwrap_or_default();
        for p in g.processes {
            if !owner_matches && !contains(&p.name, filter) && !contains(&p.command, filter) {
                continue;
            }
            let at = *into.get_or_insert_with(|| {
                let mut new = Group::default();
                new.group.owner = owner.clone();
                groups.push(new);
                groups.len() - 1
            });
            if runs_for_attn {
                attn = Some(at);
            }
            let g = &mut groups[at];
            g.group.count += 1;
            if p.cpu_cores.is_some() || p.memory.is_some() {
                g.group.cpu_cores += p.cpu_cores.unwrap_or_default();
                g.group.memory += p.memory.unwrap_or_default();
                g.rank += wire_rank(&p, msg);
            }
            kept.push((p, at));
        }
        if let Some(at) = into.filter(|_| owner_matches) {
            add_ended(&mut groups[at].group, ended);
            if msg.sort != MachineProcessSort::Memory {
                groups[at].rank += ended;
            }
        }
    }
    kept.sort_by(|(a, _), (b, _)| by_rank(a, b, msg));
    let total = kept.len();
    let mut room = Room::new(msg);
    for (p, at) in kept {
        if room.takes(groups[at].group.owner.as_ref()) {
            groups[at].group.processes.push(p);
        }
    }
    MachineProcesses {
        cpu_window_ms: processes.cpu_window_ms,
        groups: in_order(groups),
        total: total as i64,
        memory_limits: processes.memory_limits,
    }
}

fn add_ended(group: &mut MachineProcessGroup, cores: f64) {
    if cores > 0.0 {
        group.cpu_cores += cores;
        *group.ended_cpu_cores.get_or_insert_default() += cores;
    }
}

fn merge(into: &mut MachineProcessGroup, mut from: MachineProcessGroup) {
    let ended = from.ended_cpu_cores.unwrap_or_default();
    into.processes.append(&mut from.processes);
    into.count += from.count;
    into.memory += from.memory;
    into.cpu_cores += from.cpu_cores - ended;
    add_ended(into, ended);
}

fn in_order(mut groups: Vec<Group>) -> Vec<MachineProcessGroup> {
    groups.retain(|g| !g.group.processes.is_empty());
    groups.sort_by(|a, b| {
        descending(a.rank, b.rank).then(first_pid(&a.group).cmp(&first_pid(&b.group)))
    });
    groups.into_iter().map(|g| g.group).collect()
}

pub fn is_attn(owner: Option<&MachineProcessOwner>) -> bool {
    owner.is_some_and(|owner| owner.kind == MachineProcessOwnerKind::Attn)
}

pub fn filter_of(msg: &MachineProcessesMessage) -> String {
    to_lower(msg.filter.as_deref().unwrap_or_default().trim())
}

fn contains(text: &str, filter: &str) -> bool {
    to_lower(text).contains(filter)
}

/// Counts what a request lists: `limit` over all, or with `each` that many of every group and `limit` of the one in `expand`.
struct Room<'a> {
    msg: &'a MachineProcessesMessage,
    listed: HashMap<String, i64>,
}

impl Room<'_> {
    fn new(msg: &MachineProcessesMessage) -> Room<'_> {
        Room {
            msg,
            listed: HashMap::new(),
        }
    }

    fn takes(&mut self, owner: Option<&MachineProcessOwner>) -> bool {
        let (group, most) = match self.msg.each {
            None => ("", self.msg.limit),
            Some(each) => {
                let group = group_id(owner);
                let expanded = group == self.msg.expand.as_deref().unwrap_or_default();
                (group, if expanded { self.msg.limit } else { each })
            }
        };
        let listed = self.listed.entry(group.into()).or_default();
        *listed += 1;
        *listed <= most
    }
}

fn group_id(owner: Option<&MachineProcessOwner>) -> &str {
    match owner {
        None => "outside",
        Some(owner) if owner.kind == MachineProcessOwnerKind::Attn => "attn",
        Some(owner) => owner.id.as_deref().unwrap_or_default(),
    }
}

fn descending(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

fn by_rank(a: &MachineProcess, b: &MachineProcess, msg: &MachineProcessesMessage) -> Ordering {
    descending(wire_rank(a, msg), wire_rank(b, msg)).then(a.pid.cmp(&b.pid))
}

fn wire_rank(p: &MachineProcess, msg: &MachineProcessesMessage) -> f64 {
    match (p.cpu_cores, p.memory) {
        (None, None) => -1.0,
        (_, memory) if msg.sort == MachineProcessSort::Memory => memory.unwrap_or_default() as f64,
        (cpu_cores, _) => cpu_cores.unwrap_or_default(),
    }
}

fn first_pid(g: &MachineProcessGroup) -> i64 {
    g.processes.first().map(|p| p.pid).unwrap_or_default()
}

fn short_command(command: &str) -> String {
    if command.len() <= LONGEST_COMMAND {
        return command.into();
    }
    let end = command.floor_char_boundary(LONGEST_COMMAND);
    format!("{}…", &command[..end])
}

#[cfg(test)]
mod tests;
