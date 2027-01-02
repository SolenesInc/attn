//! The Machines tile's process list: what runs on every machine, grouped by owner, as each
//! machine filters, sorts and limits it (D11 of s-q3a6rm), and the signals the tile sends to one
//! process (D12).

use std::collections::HashMap;

use attn_client::Reply;
use attn_protocol::{
    MachineHealth, MachineProcessOwner, MachineProcessOwnerKind, MachineProcessSort,
    MachineProcessesMessage, MachineProcessesResultMessage, MachineSignal, MachineSignalMessage,
};
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::{Machines, ProfileState, recording};
use crate::State;
use crate::action::Action;
use crate::keymap::Press;
use crate::requests::{Answer, Scope, SlotKey};

/// The filter field, which holds the keyboard while the tile has it.
pub(crate) const FILTER: &str = "machines.filter";

/// The processes the tile asks for in the group it unfolds: more than a 1440-point display is
/// tall, and a process further down is one the filter finds.
const LIMIT: i64 = 50;
/// The processes each other group shows: Victor saw the list with three on ask a-34ptar.
const EACH: usize = 3;
/// How long the groups stand still before the busiest rises again, so a row can be read and
/// pressed: five answers.
const SETTLED: f64 = 10.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Cpu,
    Memory,
}

impl Sort {
    fn wire(self) -> MachineProcessSort {
        match self {
            Sort::Memory => MachineProcessSort::Memory,
            Sort::Cpu => MachineProcessSort::Cpu,
        }
    }
}

/// What one machine last answered.
#[derive(Default)]
pub(crate) struct Host {
    in_flight: bool,
    dirty: bool,
    asked_at: Option<f64>,
    listing: Option<Listing>,
    refused: Option<String>,
}

#[derive(Default)]
pub(crate) struct Table {
    pub(crate) filter: TextEdit,
    pub(crate) sort: Sort,
    hosts: HashMap<String, Host>,
    pub(crate) picked: Option<Pick>,
    pub(crate) marks: HashMap<(String, Named), Mark>,
    pointed: bool,
    order: Vec<(String, String)>,
    ordered_at: Option<f64>,
    resorts: bool,
    reorders: bool,
}

impl Table {
    fn holds_order(&self) -> bool {
        self.picked.is_some() || self.pointed
    }

    pub(super) fn listing(&self, host: &str) -> Option<&Listing> {
        self.hosts.get(host)?.listing.as_ref()
    }

    pub(super) fn refusals(&self) -> impl Iterator<Item = (&str, &str)> {
        (self.hosts.iter())
            .filter_map(|(host, said)| Some((host.as_str(), said.refused.as_deref()?)))
    }

    fn group(&self, host: &str, key: &str) -> Option<&Group> {
        let listing = self.listing(host)?;
        listing.groups.iter().find(|g| g.owner.key() == key)
    }

    /// The machine and the owner the reader picked, or picked a process of.
    pub(super) fn picked_owner(&self) -> Option<(&str, &Owner)> {
        let picked = self.picked.as_ref()?;
        let listing = self.listing(picked.host())?;
        Some((picked.host(), listing.owner_of(picked)?))
    }

    fn settle(&mut self, now: f64) {
        let mut listed: Vec<(f64, i64, (String, String))> = (self.hosts.iter())
            .flat_map(|(host, said)| {
                (said.listing.iter().flat_map(|l| &l.groups))
                    .map(move |g| (g.cpu, g.memory, (host.clone(), g.owner.key())))
            })
            .collect();
        let settles = self.resorts || (self.reorders && !self.holds_order());
        if settles {
            listed.sort_by(|a, b| {
                let by = match self.sort {
                    Sort::Cpu => b.0.total_cmp(&a.0),
                    Sort::Memory => b.1.cmp(&a.1),
                };
                by.then_with(|| a.2.cmp(&b.2))
            });
            self.order = listed.into_iter().map(|(_, _, row)| row).collect();
            self.ordered_at = Some(now);
        } else {
            let listed: Vec<(String, String)> = listed.into_iter().map(|(_, _, row)| row).collect();
            self.order.retain(|row| listed.contains(row));
            let new: Vec<(String, String)> = (listed.into_iter())
                .filter(|row| !self.order.contains(row))
                .collect();
            self.order.extend(new);
        }
        if self.hosts.values().all(|host| !host.in_flight) {
            self.resorts = false;
            self.reorders = false;
        }
    }
}

/// A group as the list shows it: the first of its processes, or all it knows of once picked.
pub(super) struct Shown<'a> {
    pub(super) host: &'a str,
    pub(super) group: &'a Group,
    pub(super) processes: &'a [Process],
    pub(super) more: i64,
}

pub(super) fn shown(machines: &ProfileState) -> Vec<Shown<'_>> {
    let table = &machines.table;
    let picked = table.picked_owner();
    (table.order.iter())
        .filter_map(|(host, key)| Some((host.as_str(), table.group(host, key)?)))
        .filter(|(host, group)| machines.in_scope(host, &group.owner))
        .map(|(host, group)| {
            let known = group.processes.len();
            let most = match picked {
                Some((on, owner)) if on == host && *owner == group.owner => known,
                _ => EACH.min(known),
            };
            Shown {
                host,
                group,
                processes: &group.processes[..most],
                more: group.count - most as i64,
            }
        })
        .collect()
}

/// What an agent on the machine `host` may use without a limit of its own, where it is known.
pub(super) fn normal_limit(machines: &ProfileState, host: &str) -> Option<i64> {
    machines
        .table
        .hosts
        .get(host)?
        .listing
        .as_ref()?
        .normal_limit
}

fn picks(machines: &ProfileState) -> Vec<Pick> {
    shown(machines)
        .into_iter()
        .flat_map(|shown| {
            let host = shown.host.to_owned();
            let group = Pick::Group {
                host: host.clone(),
                owner: shown.group.owner.key(),
            };
            std::iter::once(group).chain(shown.processes.iter().map(move |p| Pick::Process {
                host: host.clone(),
                named: p.named.clone(),
            }))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Listing {
    pub(crate) groups: Vec<Group>,
    /// What an agent there may use without a limit of its own.
    pub(crate) normal_limit: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) owner: Owner,
    pub(crate) limit: Option<Limit>,
    pub(crate) cpu: f64,
    pub(crate) memory: i64,
    pub(crate) count: i64,
    pub(crate) processes: Vec<Process>,
}

/// The most memory an owner's processes may use together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limit {
    pub(crate) bytes: i64,
    /// The user gave it this one, in place of the normal limit.
    pub(crate) own: bool,
}

impl Limit {
    fn of(owner: &MachineProcessOwner) -> Option<Limit> {
        Some(Limit {
            bytes: owner.memory_limit.filter(|bytes| *bytes > 0)?,
            own: owner.memory_limit_own.unwrap_or_default(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Session { id: String, name: String },
    Terminal { id: String, name: String },
    Program { id: String, name: String },
    Attn,
    Outside,
}

impl Owner {
    pub(super) fn named(owner: Option<&MachineProcessOwner>) -> Owner {
        let Some(owner) = owner else {
            return Owner::Outside;
        };
        let id = owner.id.clone().unwrap_or_default();
        let name = owner.name.clone();
        match owner.kind {
            MachineProcessOwnerKind::Session => Owner::Session { id, name },
            MachineProcessOwnerKind::Terminal => Owner::Terminal { id, name },
            MachineProcessOwnerKind::Program => Owner::Program { id, name },
            MachineProcessOwnerKind::Attn | MachineProcessOwnerKind::Unrecognized(_) => Owner::Attn,
        }
    }

    pub(super) fn session_key(id: &str) -> String {
        format!("session-{id}")
    }

    pub(crate) fn key(&self) -> String {
        match self {
            Owner::Session { id, .. } => Owner::session_key(id),
            Owner::Terminal { id, .. } => format!("terminal-{id}"),
            Owner::Program { id, .. } => format!("program-{id}"),
            Owner::Attn => "attn".into(),
            Owner::Outside => "outside".into(),
        }
    }

    /// As `machine_processes` names a group to unfold.
    fn expand(&self) -> String {
        match self {
            Owner::Session { id, .. } | Owner::Terminal { id, .. } | Owner::Program { id, .. } => {
                id.clone()
            }
            Owner::Attn | Owner::Outside => self.key(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Owner::Session { name, .. }
            | Owner::Terminal { name, .. }
            | Owner::Program { name, .. } => name,
            Owner::Attn => "attn",
            Owner::Outside => "Not started by attn",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Process {
    pub(crate) named: Named,
    pub(crate) line: String,
    pub(crate) program: usize,
    pub(crate) command: String,
    pub(crate) user: String,
    pub(crate) cpu: Option<f64>,
    pub(crate) memory: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Named {
    pub(crate) pid: i64,
    pub(crate) started_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Group { host: String, owner: String },
    Process { host: String, named: Named },
}

impl Pick {
    pub(crate) fn row_key(&self) -> String {
        match self {
            Pick::Group { host, owner } => format!("machines.group.{host}.{owner}"),
            Pick::Process { host, named } => format!("machines.process.{host}.{}", named.pid),
        }
    }

    pub(super) fn host(&self) -> &str {
        match self {
            Pick::Group { host, .. } | Pick::Process { host, .. } => host,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Term,
    Kill,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) sent: Signal,
    pub(crate) refused: Option<String>,
}

fn one_line(command: &str) -> String {
    command.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn named_line(name: &str, command: &str) -> (String, usize) {
    let after_name = (!name.is_empty())
        .then(|| format!("/{name}"))
        .and_then(|folder_name| {
            command.match_indices(&folder_name).find_map(|(at, _)| {
                let end = at + folder_name.len();
                matches!(command.as_bytes().get(end), None | Some(b' ')).then_some(end)
            })
        });
    let (program, arguments) = match after_name {
        Some(end) => (&command[..end], command[end..].trim_start()),
        None => command.split_once(' ').unwrap_or((command, "")),
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    let line = if arguments.is_empty() {
        program.to_owned()
    } else {
        format!("{program} {arguments}")
    };
    (line, program.len())
}

impl Listing {
    fn of(answer: &attn_protocol::MachineProcesses) -> Listing {
        Listing {
            normal_limit: answer.memory_limits.as_ref().map(|limits| limits.agent),
            groups: answer
                .groups
                .iter()
                .map(|group| Group {
                    owner: Owner::named(group.owner.as_ref()),
                    limit: group.owner.as_ref().and_then(Limit::of),
                    cpu: group.cpu_cores,
                    memory: group.memory,
                    count: group.count,
                    processes: group
                        .processes
                        .iter()
                        .map(|p| {
                            let (line, program) = named_line(&p.name, &one_line(&p.command));
                            Process {
                                named: Named {
                                    pid: p.pid,
                                    started_at: p.started_at.clone(),
                                },
                                line,
                                program,
                                command: p.command.clone(),
                                user: p.user.clone(),
                                cpu: p.cpu_cores,
                                memory: p.memory,
                            }
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn owner_of(&self, pick: &Pick) -> Option<&Owner> {
        self.groups
            .iter()
            .find(|group| match pick {
                Pick::Group { owner, .. } => group.owner.key() == *owner,
                Pick::Process { named, .. } => group.processes.iter().any(|p| p.named == *named),
            })
            .map(|group| &group.owner)
    }

    /// Its processes in the order `shown` has them, those it does not have last.
    fn ordered_as(mut self, shown: &Listing) -> Listing {
        for group in &mut self.groups {
            let Some(before) = shown.groups.iter().find(|g| g.owner == group.owner) else {
                continue;
            };
            group.processes.sort_by_key(|process| {
                before
                    .processes
                    .iter()
                    .position(|p| p.named == process.named)
                    .unwrap_or(usize::MAX)
            });
        }
        self
    }
}

pub(super) fn poll(state: &mut State, now: f64, every: Option<f64>, tx: &mut Tx) {
    let profile = &mut state.window.profile.machines;
    let Some(every) = every else {
        let hosts: Vec<String> = profile.table.hosts.keys().cloned().collect();
        for host in profile.table.hosts.values_mut() {
            host.in_flight = false;
            host.dirty = false;
        }
        for host in hosts {
            state.requests.cancel_slot(&SlotKey::MachineProcesses(host));
        }
        return;
    };
    follow(&state.window.machines, &mut state.window.profile.machines);
    let table = &mut state.window.profile.machines.table;
    table.resorts |= table.order.is_empty();
    table.reorders |= table.ordered_at.is_none_or(|at| now - at >= SETTLED);
    let mut due: Vec<String> = Vec::new();
    for (host, said) in &table.hosts {
        if said.in_flight {
            continue;
        }
        let at = said.asked_at.map_or(now, |at| at + every);
        if now < at {
            tx.wake_at(at);
        } else {
            due.push(host.clone());
            tx.wake_at(now + every);
        }
    }
    for host in due {
        ask(state, &host, now, tx);
    }
}

/// Keeps a listing for each machine that can answer.
pub(super) fn follow(machines: &Machines, profile: &mut ProfileState) {
    let answers = |id: &str| {
        let card = machines.cards.iter().find(|card| card.id == id);
        card.is_some_and(|card| card.health != MachineHealth::Unreachable)
    };
    let table = &mut profile.table;
    table.hosts.retain(|host, _| answers(host));
    for card in &machines.cards {
        if answers(&card.id) {
            table.hosts.entry(card.id.clone()).or_default();
        }
    }
    if let Some(picked) = &table.picked
        && !table.hosts.contains_key(picked.host())
    {
        table.picked = None;
    }
}

pub(super) fn request_host(state: &mut State, host: &str, now: f64, tx: &mut Tx) {
    let Some(said) = state.window.profile.machines.table.hosts.get_mut(host) else {
        return;
    };
    if said.in_flight {
        said.dirty = true;
        return;
    }
    ask(state, host, now, tx);
}

fn ask(state: &mut State, host: &str, now: f64, tx: &mut Tx) {
    let table = &state.window.profile.machines.table;
    let filter = table.filter.text.trim().to_owned();
    let sort = table.sort.wire();
    let expand = (table.picked_owner())
        .filter(|(on, _)| *on == host)
        .map(|(_, owner)| owner.expand());
    let target_host = host.to_owned();
    let reply_host = target_host.clone();
    let scope = Scope {
        profile: Some(state.current_profile_gen()),
        slot: Some(SlotKey::MachineProcesses(target_host.clone())),
    };
    let sent = state.ask_scoped(
        scope,
        move |request_id| MachineProcessesMessage {
            request_id: Some(request_id),
            host: target_host,
            filter: (!filter.is_empty()).then_some(filter),
            sort,
            limit: LIMIT,
            each: Some(EACH as i64),
            expand,
            ..MachineProcessesMessage::new()
        },
        move |state, answer, tx| {
            receive_answer(state, &reply_host, answer, tx);
        },
        tx,
    );
    if let Some(said) = state.window.profile.machines.table.hosts.get_mut(host) {
        said.asked_at = Some(now);
        said.in_flight = sent;
        said.dirty = false;
    }
}

fn ask_all(state: &mut State, now: f64, tx: &mut Tx) {
    state.window.profile.machines.table.resorts = true;
    let hosts: Vec<String> = state
        .window
        .profile
        .machines
        .table
        .hosts
        .keys()
        .cloned()
        .collect();
    for host in hosts {
        request_host(state, &host, now, tx);
    }
}

pub(crate) fn filter(state: &mut State) -> &mut TextEdit {
    state.window.machines.revision += 1;
    &mut state.window.profile.machines.table.filter
}

pub(crate) fn edited(state: &mut State, tx: &mut Tx) {
    ask_all(state, tx.clock(), tx);
}

pub(super) fn heard(reply: &Reply) -> bool {
    reply.event == "machine_processes_result"
        || (reply.event == "command_error" && reply.body["cmd"] == "machine_processes")
}

fn receive_answer(state: &mut State, host: &str, answer: Answer, tx: &mut Tx) {
    let now = tx.clock();
    let disconnected = matches!(answer, Answer::NotSent | Answer::Dropped);
    let (follow_up, late) = {
        let Some(said) = state.window.profile.machines.table.hosts.get_mut(host) else {
            return;
        };
        said.in_flight = false;
        let follow_up = std::mem::take(&mut said.dirty);
        let late = said
            .asked_at
            .is_some_and(|at| now >= at + super::TILE_EVERY);
        (follow_up, late)
    };
    if disconnected {
        return;
    }
    if follow_up {
        ask(state, host, now, tx);
        return;
    }
    let Answer::Reply(reply) = answer else {
        return;
    };
    let profile = &mut state.window.profile.machines;
    let table = &mut profile.table;
    let unfiltered = table.filter.text.trim().is_empty();
    let holds = !table.resorts && (table.holds_order() || !table.reorders);
    let Some(said) = table.hosts.get_mut(host) else {
        return;
    };
    let mut changed = true;
    match reply.parse::<MachineProcessesResultMessage>() {
        Some(result) if result.success => {
            let listing = Listing::of(&result.processes.unwrap_or_default());
            if unfiltered && let Some(recording) = profile.recordings.get_mut(host) {
                recording.listed(&listing, now);
            }
            let listing = Some(match said.listing.as_ref().filter(|_| holds) {
                Some(shown) => listing.ordered_as(shown),
                None => listing,
            });
            changed = said.refused.take().is_some() || said.listing != listing;
            said.listing = listing;
        }
        parsed => {
            said.refused = Some(
                (parsed.and_then(|result| result.error))
                    .or_else(|| reply.body["error"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "the machine did not list its processes".to_owned()),
            );
        }
    }
    let order = table.order.clone();
    table.settle(now);
    changed |= table.order != order;
    if table.picked.is_some() && table.picked_owner().is_none() {
        table.picked = None;
        changed = true;
    }
    profile.flows(now, changed, &mut state.window.machines.revision);
    if late && super::tile_on_screen(state) {
        tx.wake_at(now);
    }
}

pub(crate) fn field_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let ctx = crate::keys::machines_field_context(state, tx);
    match state.keymap.resolve(ev, tx, &ctx) {
        Press::Action(Action::MachinesKill) => return tx.key_repeat() || kill(state, tx),
        Press::Action(Action::MachinesSort) => return tx.key_repeat() || sort(state, tx),
        Press::Action(Action::MachinesRoute) => return super::take_route(state),
        _ => {}
    }
    let m = ev.mods;
    if m.cmd || m.ctrl || m.alt {
        return false;
    }
    match ev.key {
        Key::Down => step(state, 1, tx),
        Key::Up => step(state, -1, tx),
        Key::Left => super::river::step(state, 1.0),
        Key::Right => super::river::step(state, -1.0),
        Key::Enter => open_owner(state, tx),
        Key::Escape => escape(state, tx),
        _ => false,
    }
}

fn step(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let picks = picks(&state.window.profile.machines);
    if picks.is_empty() {
        return false;
    }
    let picked = state.window.profile.machines.table.picked.as_ref();
    let at = picked.and_then(|picked| picks.iter().position(|p| p == picked));
    let next = match at {
        None if by < 0 => picks.len() - 1,
        None => 0,
        Some(at) => at.saturating_add_signed(by).min(picks.len() - 1),
    };
    pick(state, Some(picks[next].clone()), tx);
    true
}

/// Picks a row, whose group then lists all its machine tells of it, or lets the picked one go.
pub(super) fn pick(state: &mut State, pick: Option<Pick>, tx: &mut Tx) {
    let profile = &mut state.window.profile.machines;
    let owner = |table: &Table| {
        (table.picked_owner()).map(|(host, owner)| (host.to_owned(), owner.clone()))
    };
    let before = owner(&profile.table);
    profile.table.picked = pick;
    let now = owner(&profile.table);
    if let Some((host, owner)) = &now
        && !profile.in_scope(host, owner)
    {
        profile.scope = None;
    }
    state.window.machines.revision += 1;
    if let Some(picked) = &state.window.profile.machines.table.picked {
        tx.scroll_into_view(picked.row_key());
    }
    tx.focus_and_reveal(FILTER, false);
    if let Some((host, _)) = now.filter(|now| before.as_ref() != Some(now)) {
        request_host(state, &host, tx.clock(), tx);
    }
}

/// Picks the row, or lets it go when it is the picked one.
pub(super) fn press(state: &mut State, pressed: Pick, tx: &mut Tx) {
    let picked = state.window.profile.machines.table.picked.as_ref() == Some(&pressed);
    pick(state, (!picked).then_some(pressed), tx);
}

/// Picks what a stream of `host`'s river stands for: the agent, or the busiest of the rest.
pub(super) fn press_stream(state: &mut State, host: &str, stream: &str, tx: &mut Tx) {
    let table = &state.window.profile.machines.table;
    let owner = if stream == recording::REST {
        let rest = (table.listing(host).into_iter())
            .flat_map(|listing| &listing.groups)
            .filter(|group| !matches!(group.owner, Owner::Session { .. }));
        rest.max_by(|a, b| a.cpu.total_cmp(&b.cpu))
            .map(|g| g.owner.key())
    } else {
        table.group(host, stream).map(|group| group.owner.key())
    };
    let Some(owner) = owner else {
        return;
    };
    let same =
        (table.picked_owner()).is_some_and(|(on, picked)| on == host && picked.key() == owner);
    let group = Pick::Group {
        host: host.to_owned(),
        owner,
    };
    pick(state, (!same).then_some(group), tx);
}

fn open_owner(state: &mut State, tx: &mut Tx) -> bool {
    let owner = state.window.profile.machines.table.picked_owner();
    let Some((_, Owner::Session { id, .. })) = owner else {
        return false;
    };
    let session = attn_protocol::SessionID::new(id);
    crate::dispatch(state, Action::OpenAgent { session }, tx);
    true
}

fn escape(state: &mut State, tx: &mut Tx) -> bool {
    let profile = &mut state.window.profile.machines;
    if !profile.table.filter.text.is_empty() {
        profile.table.filter = TextEdit::default();
        state.window.machines.revision += 1;
        ask_all(state, tx.clock(), tx);
        return true;
    }
    let left = profile.table.picked.take().is_some()
        || profile.scope.take().is_some()
        || profile.river.until.take().is_some();
    state.window.machines.revision += u64::from(left);
    left
}

pub(crate) fn run(state: &mut State, action: &Action, tx: &mut Tx) -> Option<bool> {
    let ran = match action {
        Action::MachinesKill => tx.focused() == Some(FILTER) && kill(state, tx),
        Action::MachinesSort => tx.focused() == Some(FILTER) && sort(state, tx),
        Action::MachinesRoute => tx.focused() == Some(FILTER) && super::take_route(state),
        _ => return None,
    };
    Some(ran)
}

fn sort(state: &mut State, tx: &mut Tx) -> bool {
    let next = match state.window.profile.machines.table.sort {
        Sort::Memory => Sort::Cpu,
        Sort::Cpu => Sort::Memory,
    };
    sort_by(state, next, tx);
    true
}

pub(crate) fn sort_by(state: &mut State, sort: Sort, tx: &mut Tx) {
    state.window.profile.machines.table.sort = sort;
    state.window.machines.revision += 1;
    ask_all(state, tx.clock(), tx);
    tx.focus_and_reveal(FILTER, false);
}

pub(crate) fn stop(state: &mut State, tx: &mut Tx) {
    kill(state, tx);
    tx.focus_and_reveal(FILTER, false);
}

pub(super) fn stop_row(state: &mut State, process: Pick, tx: &mut Tx) {
    pick(state, Some(process), tx);
    kill(state, tx);
}

pub(crate) fn point(state: &mut State, inside: bool) {
    state.window.profile.machines.table.pointed = inside;
}

pub(crate) fn go_to_owner(state: &mut State, tx: &mut Tx) {
    open_owner(state, tx);
}

pub(crate) fn next_signal(mark: Option<&Mark>) -> Signal {
    match mark {
        Some(_) => Signal::Kill,
        None => Signal::Term,
    }
}

fn kill(state: &mut State, tx: &mut Tx) -> bool {
    let profile = &mut state.window.profile.machines;
    let Some(Pick::Process { host, named }) = profile.table.picked.clone() else {
        return false;
    };
    let target = (host.clone(), named.clone());
    let signal = next_signal(profile.table.marks.get(&target));
    let mark = Mark {
        sent: signal,
        refused: None,
    };
    profile.table.marks.insert(target.clone(), mark);
    state.window.machines.revision += 1;
    let scope = Scope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        move |request_id| MachineSignalMessage {
            request_id: Some(request_id),
            host,
            pid: named.pid,
            started_at: named.started_at,
            signal: match signal {
                Signal::Term => MachineSignal::Term,
                Signal::Kill => MachineSignal::Kill,
            },
            ..MachineSignalMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => request_host(state, &target.0, tx.clock(), tx),
            Err(reason) => {
                if let Some(mark) = state.window.profile.machines.table.marks.get_mut(&target) {
                    mark.refused = Some(reason);
                    state.window.machines.revision += 1;
                }
            }
        },
        tx,
    );
    true
}
