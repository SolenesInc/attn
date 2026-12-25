//! The processes of a machine, under what they run for.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError, MachinePsArgs, Then, refuse};
use attn_foundation::sessionref;
use attn_foundation::setting::MACHINES_ENABLED;
use attn_machine::machinevitals::{Process, ProcessTable, signal};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    MachineProcess, MachineProcessGroup, MachineProcessOwner, MachineProcesses,
    MachineProcessesMessage, MachineProcessesResultMessage, MachineSignalMessage,
    MachineSignalResultMessage, Session,
};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, golang};
use serde::{Deserialize, Serialize};

use crate::daemon::{Daemon, Features};

pub const OWNER_ATTN: &str = "attn";
pub const OWNER_SESSION: &str = "session";
pub const OWNER_TERMINAL: &str = "terminal";
pub const OWNER_PROGRAM: &str = "program";
pub const SORT_CPU: &str = "cpu";
pub const SORT_MEMORY: &str = "memory";

const SIGNAL_KILL: &str = "kill";

pub const DEFAULT_LIMIT: i64 = 20;

// One page, where Linux cut /proc/<pid>/cmdline before 4.2. A cargo build on oma listed commands of up to 46 KB, which made
// 20 rows 280 KB (s-zgpzmf, 2026-12-05).
const LONGEST_COMMAND: usize = 4096;

/// Two processes are in one group when they have the same owner, not an equal one.
pub type Owner = Arc<MachineProcessOwner>;

/// The answer of a part that has nothing to say.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Nothing {}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::machine_processes,
        Beside,
        everyone("the handler hides what belongs to other profiles"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::machine_signal,
        Beside,
        everyone("OS process signal is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::processes_here);
    f.commands.machine(false, Daemon::signal_here);
    f.catalog("machine ps", Daemon::run_machine_ps);
}

impl Daemon {
    async fn processes_here(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: MachineProcessesMessage,
    ) -> Result<MachineProcesses, PartError> {
        self.processes_here_for_profile(&ctx, &m, "").await
    }

    async fn processes_here_for_profile(
        &self,
        ctx: &CancelCtx,
        m: &MachineProcessesMessage,
        profile: &str,
    ) -> Result<MachineProcesses, PartError> {
        let table = self.machines.processes.read(ctx).await?;
        Ok(arrange(&table, &self.process_roots(ctx, profile).await, m))
    }

    async fn signal_here(
        self: Arc<Self>,
        _: CancelCtx,
        m: MachineSignalMessage,
    ) -> Result<Nothing, PartError> {
        let (pid, at) = (m.pid, &m.started_at);
        let Some(started) = golang::parse_rfc3339(at) else {
            let message = format!("started_at {} is not an RFC3339 time", quote(at));
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        };
        let number = match &m.signal[..] {
            SIGNAL_KILL => libc::SIGKILL,
            _ => libc::SIGTERM,
        };
        self.logf(&format!(
            "machine_signal: {} to pid {pid} started at {at}",
            m.signal
        ));
        let pid = i32::try_from(pid).map_err(|_| format!("no process {pid}"))?;
        signal(pid, started, number).await?;
        Ok(Nothing {})
    }

    pub async fn process_roots(&self, ctx: &CancelCtx, profile: &str) -> HashMap<i32, Owner> {
        let attn = attn_owner();
        let mut roots = HashMap::from([(std::process::id() as i32, attn.clone())]);
        for (key, pid) in self.module_program_processes() {
            let owner = match profile.is_empty() || key.profile == profile {
                true => Arc::new(MachineProcessOwner {
                    kind: OWNER_PROGRAM.into(),
                    id: Some(format!("{}/{}", key.module, key.program)),
                    name: format!("{} of {}", key.program, key.module),
                }),
                false => attn.clone(),
            };
            roots.insert(pid, owner);
        }
        let hosts = self.backend.worker_pids().into_values();
        roots.extend(hosts.map(|pid| (pid, attn.clone())));
        let mut sessions = HashMap::new();
        for (terminal, pid) in self.backend.shell_pids() {
            let owner = self.terminal_owner(ctx, &terminal, &mut sessions, profile, &attn);
            roots.insert(pid, owner.await);
        }
        roots
    }

    /// With a profile, what belongs to another one shows as attn's.
    async fn terminal_owner(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        sessions: &mut HashMap<String, Owner>,
        profile: &str,
        attn: &Owner,
    ) -> Owner {
        let Some(id) = self.terminals.owner(terminal) else {
            if !profile.is_empty() {
                return attn.clone();
            }
            let info = self.backend.session_info(ctx, terminal).await;
            let title = info.map(|info| info.title).unwrap_or_default();
            return Arc::new(MachineProcessOwner {
                kind: OWNER_TERMINAL.into(),
                id: Some(terminal.into()),
                name: match title.is_empty() {
                    true => terminal.into(),
                    false => title,
                },
            });
        };
        if let Some(owner) = sessions.get(&id) {
            return owner.clone();
        }
        let session = match profile {
            "" => self.store.session(&id).await,
            profile => self.store.for_profile(profile).session(&id).await,
        };
        let owner = match session {
            None if !profile.is_empty() => attn.clone(),
            session => Arc::new(MachineProcessOwner {
                kind: OWNER_SESSION.into(),
                name: session.map_or_else(
                    || sessionref::short(&id).into(),
                    |found| display_name(&found),
                ),
                id: Some(id.clone()),
            }),
        };
        sessions.insert(id, owner.clone());
        owner
    }

    async fn machine_processes(self: Arc<Self>, from: From<Self>, m: MachineProcessesMessage) {
        let mut answer = MachineProcessesResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..MachineProcessesResultMessage::new()
        };
        let profile = from.client.selected_profile();
        match self.read_processes(self.life.ctx(), m, &profile).await {
            Ok(processes) => (answer.success, answer.processes) = (true, Some(processes)),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn machine_signal(self: Arc<Self>, from: From<Self>, m: MachineSignalMessage) {
        let mut answer = MachineSignalResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..MachineSignalResultMessage::new()
        };
        let sent = match self.on(&MACHINES_ENABLED) {
            true => self.call_machine::<_, Nothing>(self.life.ctx(), m).await,
            false => Err(MACHINES_ENABLED.refusal().into()),
        };
        match sent {
            Ok(_) => answer.success = true,
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn read_processes(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: MachineProcessesMessage,
        profile: &str,
    ) -> Result<MachineProcesses, PartError> {
        if !self.on(&MACHINES_ENABLED) {
            return Err(MACHINES_ENABLED.refusal().into());
        }
        if m.limit < 1 {
            let message = format!("limit is {}; list at least 1 process", m.limit);
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        }
        if let Some(each) = m.each.filter(|each| *each < 1) {
            let message = format!("each is {each}; list at least 1 process of each group");
            return Err(refuse(REFUSAL_INVALID_INPUT, message).into());
        }
        if self.machine_for(&m.host).is_here() {
            return self.processes_here_for_profile(ctx, &m, profile).await;
        }
        let mut asked = m.clone();
        if !profile.is_empty() && !filter_of(&m).is_empty() {
            asked = MachineProcessesMessage {
                filter: None,
                limit: i32::MAX.into(),
                each: None,
                expand: None,
                ..asked
            };
        }
        let processes: MachineProcesses = self.call_machine(ctx, asked).await?;
        if profile.is_empty() {
            return Ok(processes);
        }
        let mut foreign = Vec::with_capacity(processes.groups.len());
        for group in &processes.groups {
            foreign.push(self.is_foreign(group.owner.as_ref(), profile).await);
        }
        Ok(redact(processes, &foreign, &m))
    }

    pub async fn is_foreign(&self, owner: Option<&MachineProcessOwner>, profile: &str) -> bool {
        let Some(owner) = owner else { return false };
        let id = owner.id.as_deref().unwrap_or_default();
        let session = match &owner.kind[..] {
            OWNER_ATTN => return false,
            OWNER_SESSION => id.to_string(),
            OWNER_TERMINAL => self.terminals.owner(id).unwrap_or_default(),
            _ => return true,
        };
        session.is_empty() || self.session_profile_owner(&session).await != profile
    }

    async fn run_machine_ps(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: MachinePsArgs,
    ) -> Result<Then, HandlerError> {
        if !self.on(&MACHINES_ENABLED) {
            return Err(MACHINES_ENABLED.refusal().into());
        }
        let asked = MachineProcessesMessage {
            host: self.read_machine(&args.machine).await?.id().into(),
            sort: match args.sort.is_empty() {
                true => SORT_CPU.into(),
                false => args.sort,
            },
            limit: args.limit.unwrap_or(DEFAULT_LIMIT),
            filter: Some(args.filter).filter(|filter| !filter.is_empty()),
            ..MachineProcessesMessage::new()
        };
        let processes = self.read_processes(&ctx, asked, &caller.profile).await?;
        Then::answer(&processes)
    }
}

/// Go's sessionDisplayName.
fn display_name(session: &Session) -> String {
    let title = session.title.as_deref().unwrap_or_default();
    match (session.label.trim(), title) {
        ("", "") => sessionref::short(&session.id).into(),
        ("", title) => title.into(),
        (label, _) => label.into(),
    }
}

pub fn attn_owner() -> Owner {
    Arc::new(MachineProcessOwner {
        id: None,
        kind: OWNER_ATTN.into(),
        name: "attn".into(),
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
    let owners = owners(&table.processes, roots);
    let rank = |p: &Process| match (p.unreadable, msg.sort.as_str()) {
        (true, _) => -1.0,
        (false, SORT_MEMORY) => p.memory as f64,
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
    }
}

/// What each process runs for: the nearest of itself and its parents that is a root.
fn owners(processes: &[Process], roots: &HashMap<i32, Owner>) -> HashMap<i32, Owner> {
    let parents: HashMap<i32, i32> = processes.iter().map(|p| (p.pid, p.parent)).collect();
    let mut found: HashMap<i32, Option<Owner>> = HashMap::new();
    for p in processes {
        let mut climbed = Vec::new();
        let mut at = p.pid;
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
        if let Some(owner) = roots.get(&p.pid) {
            found.insert(p.pid, Some(owner.clone()));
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
    let rank = |g: &MachineProcessGroup| match msg.sort.as_str() {
        SORT_MEMORY => g.memory as f64,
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
            if msg.sort != SORT_MEMORY {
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
    owner.is_some_and(|owner| owner.kind == OWNER_ATTN)
}

fn filter_of(msg: &MachineProcessesMessage) -> String {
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
        Some(owner) if owner.kind == OWNER_ATTN => "attn",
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
        (_, memory) if msg.sort == SORT_MEMORY => memory.unwrap_or_default() as f64,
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
