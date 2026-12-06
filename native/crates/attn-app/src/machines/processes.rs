//! The Machines tile's process table: the chosen machine's processes grouped by owner, as the
//! machine filters, sorts and limits them (D11 of s-q3a6rm), and the signals the tile sends to
//! one of them (D12).

use std::collections::HashMap;

use attn_client::Reply;
use attn_protocol::{
    MachineProcessGroup, MachineProcessesMessage, MachineProcessesResultMessage,
    MachineSignalMessage,
};
use rune::{Key, KeyEvent, TextEdit, Tx};

use crate::State;
use crate::action::Action;
use crate::keymap::{Focus, Press};

/// The filter field, which holds the keyboard while the tile has it.
pub(crate) const FILTER: &str = "machines.filter";

/// The processes the tile asks for: a tile as tall as a 1440-point display holds about 50 rows of
/// 26 points under its cards, and a process further down is one the filter finds.
const LIMIT: i64 = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Memory,
    Cpu,
}

impl Sort {
    fn wire(self) -> &'static str {
        match self {
            Sort::Memory => "memory",
            Sort::Cpu => "cpu",
        }
    }
}

/// What the tile knows of the chosen machine's processes.
#[derive(Default)]
pub(crate) struct Table {
    pub(crate) filter: TextEdit,
    pub(crate) sort: Sort,
    /// The machine the listing and the latest ask are of.
    host: Option<String>,
    /// The latest ask while it waits: an answer to any other is older, and dropped.
    latest: Option<String>,
    asked_at: Option<f64>,
    pub(crate) listing: Option<Listing>,
    pub(crate) refused: Option<String>,
    pub(crate) picked: Option<Pick>,
    pub(crate) marks: HashMap<Named, Mark>,
    /// The pointer is over the rows, which keep their order while it is, as while one is picked.
    pointed: bool,
    /// The latest ask changed the sort or the filter, so its answer sets a new order.
    reorders: bool,
}

impl Table {
    fn holds_order(&self) -> bool {
        self.picked.is_some() || self.pointed
    }
}

/// The processes one answer lists.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Listing {
    pub(crate) groups: Vec<Group>,
    pub(crate) total: i64,
    pub(crate) window_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Group {
    pub(crate) owner: Owner,
    pub(crate) cpu: f64,
    pub(crate) memory: i64,
    pub(crate) count: i64,
    pub(crate) processes: Vec<Process>,
}

/// Who started a group's processes: a session or a terminal whose shell they descend from, attn
/// itself, or nobody attn knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Session { id: String, name: String },
    Terminal { id: String, name: String },
    Attn,
    Outside,
}

impl Owner {
    fn of(group: &MachineProcessGroup) -> Owner {
        let Some(owner) = &group.owner else {
            return Owner::Outside;
        };
        let id = owner.id.clone().unwrap_or_default();
        let name = owner.name.clone();
        match owner.kind.as_str() {
            "session" => Owner::Session { id, name },
            "terminal" => Owner::Terminal { id, name },
            _ => Owner::Attn,
        }
    }

    pub(crate) fn key(&self) -> String {
        match self {
            Owner::Session { id, .. } => format!("session-{id}"),
            Owner::Terminal { id, .. } => format!("terminal-{id}"),
            Owner::Attn => "attn".into(),
            Owner::Outside => "outside".into(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Owner::Session { name, .. } | Owner::Terminal { name, .. } => name,
            Owner::Attn => "attn",
            Owner::Outside => "not started by attn",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Process {
    pub(crate) named: Named,
    /// The command line on one line without its program's folder, and how long its program's
    /// name is there, which the row sets apart from the arguments.
    pub(crate) line: String,
    pub(crate) program: usize,
    /// The command line as the machine gave it, which a picked row shows whole and copies.
    pub(crate) command: String,
    pub(crate) user: String,
    /// Busy cores and resident bytes; none where the machine's user cannot read them.
    pub(crate) cpu: Option<f64>,
    pub(crate) memory: Option<i64>,
}

/// A process as a signal names it: its pid, and its start time, so a reused pid is never
/// signalled (D12).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Named {
    pub(crate) pid: i64,
    pub(crate) started_at: String,
}

/// The row the keyboard is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Group(String),
    Process(Named),
}

impl Pick {
    pub(crate) fn row_key(&self) -> String {
        match self {
            Pick::Group(owner) => format!("machines.group.{owner}"),
            Pick::Process(named) => format!("machines.process.{}", named.pid),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Term,
    Kill,
}

/// A process the tile sent a signal to: the last signal, and the machine's words if it refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) sent: Signal,
    pub(crate) refused: Option<String>,
}

/// A command line as one line: an argument may hold newlines, such as an agent's JSON settings.
fn one_line(command: &str) -> String {
    command.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `command` as a row shows it: its program without the program's folder, then its arguments.
/// The program ends where the process's `name` ends after a folder, so a path with spaces, such
/// as a macOS app's, stays whole; else at the first space.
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
            groups: answer
                .groups
                .iter()
                .map(|group| Group {
                    owner: Owner::of(group),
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
            total: answer.total,
            window_ms: answer.cpu_window_ms,
        }
    }

    /// Every row in the order the table shows them: each group, then its processes.
    pub(crate) fn picks(&self) -> Vec<Pick> {
        self.groups
            .iter()
            .flat_map(|group| {
                std::iter::once(Pick::Group(group.owner.key())).chain(
                    group
                        .processes
                        .iter()
                        .map(|p| Pick::Process(p.named.clone())),
                )
            })
            .collect()
    }

    fn owner_of(&self, pick: &Pick) -> Option<&Owner> {
        self.groups
            .iter()
            .find(|group| match pick {
                Pick::Group(key) => group.owner.key() == *key,
                Pick::Process(named) => group.processes.iter().any(|p| p.named == *named),
            })
            .map(|group| &group.owner)
    }

    /// This listing in `shown`'s order: each group and process where it stood, and the ones new to
    /// the table after them, in the machine's order.
    fn ordered_as(mut self, shown: &Listing) -> Listing {
        let at = |key: &str| shown.groups.iter().position(|g| g.owner.key() == key);
        self.groups
            .sort_by_key(|group| at(&group.owner.key()).unwrap_or(usize::MAX));
        for group in &mut self.groups {
            let Some(before) = at(&group.owner.key()).map(|i| &shown.groups[i]) else {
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

    fn holds(&self, named: &Named) -> bool {
        self.groups
            .iter()
            .any(|group| group.processes.iter().any(|p| p.named == *named))
    }
}

/// Asks for the table on the tile's tick while the tile shows, and at once when the chosen
/// machine changed. A tick does not ask while an ask waits; a keystroke does (`edited`).
pub(crate) fn poll(state: &mut State, now: f64, every: Option<f64>, tx: &mut Tx) {
    follow(state);
    let Some(every) = every else {
        state.window.machines.table.latest = None;
        return;
    };
    let table = &state.window.machines.table;
    if table.host.is_none() || table.latest.is_some() {
        return;
    }
    let due = table.asked_at.map_or(now, |at| at + every);
    if now < due {
        tx.wake_at(due);
        return;
    }
    ask(state, now, false);
    tx.wake_at(now + every);
}

/// Forgets what the table knows of a machine no longer chosen, its rows, its pick and its marks,
/// so they never show or act under another machine, connected or not.
pub(crate) fn follow(state: &mut State) {
    let machines = &mut state.window.machines;
    let host = super::chosen(machines).map(|card| card.id.clone());
    if host == machines.table.host {
        return;
    }
    machines.table = Table {
        filter: std::mem::take(&mut machines.table.filter),
        sort: machines.table.sort,
        host,
        ..Table::default()
    };
    machines.revision += 1;
}

fn ask(state: &mut State, now: f64, reorders: bool) {
    follow(state);
    let Some(host) = state.window.machines.table.host.clone() else {
        return;
    };
    let request_id = state.next_request_id();
    let table = &state.window.machines.table;
    let filter = table.filter.text.trim().to_owned();
    let sent = state.daemon.send(&MachineProcessesMessage {
        request_id: Some(request_id.clone()),
        host: host.clone(),
        filter: (!filter.is_empty()).then_some(filter),
        sort: table.sort.wire().into(),
        limit: LIMIT,
        ..MachineProcessesMessage::new()
    });
    let table = &mut state.window.machines.table;
    table.reorders = reorders || (table.latest.is_some() && table.reorders);
    table.asked_at = Some(now);
    table.latest = sent.is_ok().then_some(request_id);
}

/// The filter field's text, which the field edits; its caret moves show too.
pub(crate) fn filter(state: &mut State) -> &mut TextEdit {
    state.window.machines.revision += 1;
    &mut state.window.machines.table.filter
}

/// The filter changed: the machine is asked at once with it (D11).
pub(crate) fn edited(state: &mut State, tx: &mut Tx) {
    ask(state, tx.clock(), true);
}

/// Whether `reply` answers a process table's ask, this window's or another's.
pub(crate) fn listing(reply: &Reply) -> bool {
    reply.event == "machine_processes_result"
        || (reply.event == "command_error" && reply.body["cmd"] == "machine_processes")
}

/// Takes the answer to the latest ask; `None` for any other reply, an older answer among them.
/// Otherwise whether what the table shows changed.
pub(crate) fn receive(state: &mut State, reply: &Reply) -> Option<bool> {
    let machines = &mut state.window.machines;
    let table = &mut machines.table;
    let latest = table.latest.as_deref();
    let ours = match reply.event.as_str() {
        "machine_processes_result" => latest == Some(reply.request_id.as_str()),
        _ => latest.is_some() && listing(reply),
    };
    if !ours {
        return None;
    }
    table.latest = None;
    let held = (table.holds_order() && !table.reorders)
        .then_some(table.listing.as_ref())
        .flatten();
    let (listing, refused) = match reply.parse::<MachineProcessesResultMessage>() {
        Some(result) if result.success => (
            result
                .processes
                .as_ref()
                .map(|answer| match held {
                    Some(shown) => Listing::of(answer).ordered_as(shown),
                    None => Listing::of(answer),
                })
                .or(Some(Listing {
                    groups: Vec::new(),
                    total: 0,
                    window_ms: 0,
                })),
            None,
        ),
        Some(result) => (
            table.listing.clone(),
            Some(
                result
                    .error
                    .unwrap_or_else(|| "the machine did not list its processes".into()),
            ),
        ),
        None => (
            table.listing.clone(),
            Some(
                reply.body["error"]
                    .as_str()
                    .unwrap_or("the machine did not list its processes")
                    .to_owned(),
            ),
        ),
    };
    let changed = listing != table.listing || refused != table.refused;
    if !changed {
        return Some(false);
    }
    if let Some(listing) = &listing {
        table.marks.retain(|named, _| listing.holds(named));
        if let Some(picked) = &table.picked
            && !listing.picks().contains(picked)
        {
            table.picked = None;
        }
    }
    table.listing = listing;
    table.refused = refused;
    machines.revision += 1;
    Some(true)
}

/// The filter field's own keys: the kill, sort and route chords, which fields keep from the keymap, the
/// arrows to move between the rows, Return to go to the agent of the row's group, and Escape to
/// clear the filter, then the row.
pub(crate) fn field_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match state.keymap.press(ev, tx, Focus::default()) {
        Press::Action(Action::MachinesKill) => return tx.key_repeat() || kill(state, tx),
        Press::Action(Action::MachinesSort) => return tx.key_repeat() || sort(state, tx),
        Press::Action(Action::MachinesRoute) => return super::take_route(state, tx),
        _ => {}
    }
    let m = ev.mods;
    if m.cmd || m.ctrl || m.alt {
        return false;
    }
    match ev.key {
        Key::Down => step(state, 1, tx),
        Key::Up => step(state, -1, tx),
        Key::Enter => open_owner(state, tx),
        Key::Escape => escape(state, tx),
        _ => false,
    }
}

fn step(state: &mut State, by: isize, tx: &mut Tx) -> bool {
    let machines = &mut state.window.machines;
    let table = &mut machines.table;
    let Some(picks) = table.listing.as_ref().map(Listing::picks) else {
        return false;
    };
    if picks.is_empty() {
        return false;
    }
    let at = table
        .picked
        .as_ref()
        .and_then(|picked| picks.iter().position(|p| p == picked));
    let next = match at {
        None => 0,
        Some(at) => at.saturating_add_signed(by).min(picks.len() - 1),
    };
    tx.scroll_into_view(picks[next].row_key());
    table.picked = Some(picks[next].clone());
    machines.revision += 1;
    true
}

/// Picks a row, as a click on it does, and gives the filter the keyboard back.
pub(crate) fn pick(state: &mut State, pick: Pick, tx: &mut Tx) {
    let machines = &mut state.window.machines;
    machines.table.picked = Some(pick);
    machines.revision += 1;
    tx.focus(FILTER, false);
}

fn open_owner(state: &mut State, tx: &mut Tx) -> bool {
    let table = &state.window.machines.table;
    let owner = table
        .picked
        .as_ref()
        .zip(table.listing.as_ref())
        .and_then(|(picked, listing)| listing.owner_of(picked));
    let Some(Owner::Session { id, .. }) = owner else {
        return false;
    };
    let session = id.clone();
    crate::dispatch(state, Action::OpenAgent { session }, tx);
    true
}

fn escape(state: &mut State, tx: &mut Tx) -> bool {
    let machines = &mut state.window.machines;
    if !machines.table.filter.text.is_empty() {
        machines.table.filter = TextEdit::default();
        machines.revision += 1;
        ask(state, tx.clock(), true);
        return true;
    }
    if machines.table.picked.take().is_some() {
        machines.revision += 1;
        return true;
    }
    false
}

/// Runs the tile's chords from the menu bar or the palette while the filter holds the keyboard:
/// kill, sort and where new delegations go. `None` for any other action.
pub(crate) fn run(state: &mut State, action: &Action, tx: &mut Tx) -> Option<bool> {
    let ran = match action {
        Action::MachinesKill => tx.focused() == Some(FILTER) && kill(state, tx),
        Action::MachinesSort => tx.focused() == Some(FILTER) && sort(state, tx),
        Action::MachinesRoute => tx.focused() == Some(FILTER) && super::take_route(state, tx),
        _ => return None,
    };
    Some(ran)
}

fn sort(state: &mut State, tx: &mut Tx) -> bool {
    let next = match state.window.machines.table.sort {
        Sort::Memory => Sort::Cpu,
        Sort::Cpu => Sort::Memory,
    };
    sort_by(state, next, tx);
    true
}

/// Sorts the table by `sort`, as its switch does, and asks the machine again.
pub(crate) fn sort_by(state: &mut State, sort: Sort, tx: &mut Tx) {
    let machines = &mut state.window.machines;
    machines.table.sort = sort;
    machines.revision += 1;
    ask(state, tx.clock(), true);
    tx.focus(FILTER, false);
}

/// Stops the picked process from its Stop button: TERM, then KILL, as the kill chord does.
pub(crate) fn stop(state: &mut State, tx: &mut Tx) {
    kill(state, tx);
    tx.focus(FILTER, false);
}

/// Stops a process from the icon its row shows under the pointer: picks it, then Stop.
pub(crate) fn stop_row(state: &mut State, named: Named, tx: &mut Tx) {
    pick(state, Pick::Process(named), tx);
    kill(state, tx);
}

/// Whether the pointer is over the rows, which hold their order while it is.
pub(crate) fn point(state: &mut State, inside: bool) {
    state.window.machines.table.pointed = inside;
}

/// Goes to the agent that owns the picked row, as Return does.
pub(crate) fn go_to_owner(state: &mut State, tx: &mut Tx) {
    open_owner(state, tx);
}

/// The signal a stop sends next to a process the tile marked as `mark`: TERM first, then KILL
/// once it sent one, whether or not the machine refused it (D12).
pub(crate) fn next_signal(mark: Option<&Mark>) -> Signal {
    match mark {
        Some(_) => Signal::Kill,
        None => Signal::Term,
    }
}

/// Sends TERM to the picked process, or KILL when the tile already signalled it (D12).
fn kill(state: &mut State, tx: &mut Tx) -> bool {
    let table = &state.window.machines.table;
    let (Some(Pick::Process(named)), Some(host)) = (table.picked.clone(), table.host.clone())
    else {
        return false;
    };
    let signal = next_signal(table.marks.get(&named));
    let machines = &mut state.window.machines;
    machines.table.marks.insert(
        named.clone(),
        Mark {
            sent: signal,
            refused: None,
        },
    );
    machines.revision += 1;
    let target = named.clone();
    state.ask(
        move |request_id| MachineSignalMessage {
            request_id: Some(request_id),
            host,
            pid: named.pid,
            started_at: named.started_at,
            signal: match signal {
                Signal::Term => "term",
                Signal::Kill => "kill",
            }
            .into(),
            ..MachineSignalMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => ask(state, tx.clock(), false),
            Err(reason) => {
                let machines = &mut state.window.machines;
                if let Some(mark) = machines.table.marks.get_mut(&target) {
                    mark.refused = Some(reason);
                    machines.revision += 1;
                }
            }
        },
        tx,
    );
    true
}
