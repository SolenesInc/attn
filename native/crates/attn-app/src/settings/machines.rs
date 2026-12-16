//! Settings → Machines: every machine of the home, this one and the home's own included, each
//! with its state and one status line. The chosen row holds what can be done with it: move the
//! home there, update it, re-pair or remove it, and its details. A machine is added by its ssh
//! destination, and named by it unless a name is given.

use attn_client::{Connection, Reply, Slices};
use attn_protocol::{
    AddOutpostMessage, ConnectOutpostInTerminalMessage, HomeMove, HomeMoveAgent, HomeMoveMessage,
    HomeMoveProgressMessage, HomeMoveResultMessage, HomeMoveRollbackMessage, HomeMoveStatusMessage,
    HomePath, HomePathSetMessage, HomePathsMessage, OutpostInfo, OutpostNotebook,
    ProfileActionResultMessage, RemoveOutpostMessage, RepairOutpostMessage,
    SetMachineGroupsMessage, SetSettingMessage, UnregisterMessage, UpdateOutpostMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Actions, Banner, BannerTone, Block, Facts, Field, Inline, List, Notice, Prose, Refusal,
    Section, Stack, Status,
};
use attn_ui::system::{
    Button, FieldState, ListRow, Look, Reveal, Size, Tone, Type, line_box, tag, words,
};
use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::TextInput;

use crate::State;
use crate::action::Action;
use crate::requests::Answer;

pub(crate) mod agent;
pub(crate) mod fix;

const NOT_CONNECTED: &str = "Connect to the home daemon to change machines.";
const COMMANDS: &[&str] = &[
    "add_outpost",
    "repair_outpost",
    "remove_outpost",
    "update_outpost",
    "connect_outpost_in_terminal",
];
const LIST: &str = "settings.machines.list";
/// The row of the home's machine, wherever the home runs.
const HOME_ROW: &str = "home";
const PROJECTS: &str = "projects_directory";
const DEFAULT_PROJECTS: &str = "~/projects";
/// The feature that shows each machine's projects folder here.
const RESOLVER: &str = "repository_resolver_enabled";

#[derive(Default)]
pub(crate) struct Machines {
    name: TextEdit,
    destination: TextEdit,
    /// The name and destination of the machine last added, until a list holds it.
    submitted: Option<(String, String)>,
    /// The row that holds the page's actions.
    chosen: Option<String>,
    /// The row whose details show.
    details: Option<String>,
    /// The machine whose Remove asks to confirm closing its terminals.
    removing: Option<String>,
    terminal_error: Option<String>,
    /// Why the daemon refused the last machine command. It outlasts the page.
    command_error: Option<String>,
    moving: Option<Move>,
    /// Monotonic token for `check_move` requests, so stale replies never clobber a newer check or an active move.
    check_seq: u64,
    /// This machine's latest move, as its daemon last told it.
    last_move: Option<HomeMove>,
    /// How the last move from this window ended, until its band is dismissed.
    told: Option<Told>,
    /// Why the last Roll back or Stop waiting from the band failed.
    band_error: Option<String>,
    fixer: agent::Fixer,
    projects: Option<RowEdit>,
    groups: Option<RowEdit>,
}

/// A machine's projects folder or groups while they are changed in place.
struct RowEdit {
    row: String,
    edit: TextEdit,
    saving: bool,
    error: Option<String>,
}

/// A move of the home to one machine, from its checks until it ends.
struct Move {
    id: String,
    name: String,
    step: MoveStep,
    /// The id the daemon gave this move once it began, so only its own record says how it ended.
    move_id: Option<String>,
    /// Whether this window waits on the daemon for the move's answer, after it lost the move command's own.
    waited: bool,
    /// The bytes the copy has sent and their total, while the copy runs.
    copied: Option<(i64, i64)>,
    /// The home's agents the move wraps up before its first step, as the daemon last said, while it waits for them.
    waiting: Vec<HomeMoveAgent>,
}

enum MoveStep {
    Checking(u64),
    Checked(HomeMove),
    /// The checks run again, and the last ones show meanwhile.
    Rechecking(HomeMove, u64),
    /// How many of the move's steps have begun.
    Moving(usize),
    Failed(String),
    /// The move began, and ended without committing, for this reason.
    Stopped(String),
}

enum Told {
    Moved { to: String },
    RollingBack,
    RolledBack,
}

/// The steps of a move as its band and its row count them; the daemon names the first four.
const DAEMON_STEPS: [&str; 4] = ["fence", "copy", "build", "commit"];
const STEPS: usize = 6;

/// A step's label, with the copy's bytes while it runs.
fn step_text(step: usize, name: &str, copied: Option<(i64, i64)>) -> String {
    match copied {
        Some((sent, total)) if step == 2 => format!(
            "{} · {} of {}",
            step_label(step, name),
            bytes_text(sent),
            bytes_text(total)
        ),
        _ => step_label(step, name),
    }
}

fn step_label(step: usize, name: &str) -> String {
    match step {
        1 => "Stop changes".to_owned(),
        2 => format!("Copy to {name}"),
        3 => "Build database".to_owned(),
        4 => "Switch roles".to_owned(),
        5 => format!("Start home on {name}"),
        _ => "Reconnect".to_owned(),
    }
}

fn panel(state: &mut State) -> &mut Machines {
    &mut state.window.settings.machines
}

/// Starts the page afresh when it comes into view.
pub(super) fn arrive(state: &mut State) {
    if super::is_open(state) && state.window.settings.section == super::Section::Machines {
        let machines = panel(state);
        machines.removing = None;
        machines.terminal_error = None;
        machines.details = None;
        read_home_paths(state);
    }
}

/// Asks the home for its paths that don't exist on its machine; the answer, and each change after it, comes as a
/// fact.
fn read_home_paths(state: &mut State) {
    if connected(state) {
        let _ = state.daemon.send(&HomePathsMessage::new());
    }
}

/// The home's paths that don't exist on its machine, as it last listed them.
fn home_paths(state: &State) -> &[HomePath] {
    state
        .facts
        .home_paths
        .as_ref()
        .as_ref()
        .map_or(&[], |listed| listed.paths.as_slice())
}

/// Reads this machine's move and the home's paths again whenever the connection changes, reads the
/// paths again when a profile switch drops them, and clears the typed destination once a list
/// holds the machine just added, unless the person typed another since.
pub(super) fn follow(state: &mut State, changed: Slices, home_closed: bool, tx: &mut Tx) {
    let paths_dropped = changed.intersects(Slices::HOME_PATHS) && state.facts.home_paths.is_none();
    if changed.intersects(Slices::CONNECTION) {
        follow_connection(state);
        read_home_paths(state);
        if !home_closed
            && matches!(
                state.facts.connection,
                Connection::Connected | Connection::HomeUnreachable(_)
            )
        {
            read_last_move(state, tx);
        }
    } else if paths_dropped {
        read_home_paths(state);
    }
    if !changed.intersects(Slices::OUTPOSTS) {
        return;
    }
    if waiting_move(state).is_some() {
        read_last_move(state, tx);
    }
    let listed = state.facts.outposts.clone();
    let machines = panel(state);
    let Some((name, destination)) = machines.submitted.clone() else {
        return;
    };
    if !listed.iter().any(|o| o.destination == destination) {
        return;
    }
    let typed = machines.name.text.trim();
    let unchanged =
        (typed.is_empty() || typed == name) && machines.destination.text.trim() == destination;
    if unchanged {
        machines.name = TextEdit::default();
        machines.destination = TextEdit::default();
    }
    machines.submitted = None;
}

/// Takes a `command_error` for a machine command no request waits for; whether it was one.
pub(crate) fn refused(state: &mut State, reply: &Reply) -> bool {
    let cmd = reply.body["cmd"].as_str().unwrap_or_default();
    if reply.event != "command_error" || !COMMANDS.contains(&cmd) {
        return false;
    }
    let error = reply.body["error"].as_str().unwrap_or_default();
    panel(state).command_error = Some(match error {
        "daemon_recovering" => "The home daemon is recovering. Try again when it is ready.".into(),
        "" => format!("Could not {}", cmd.replacen('_', " ", 1)),
        error => error.to_owned(),
    });
    true
}

/// Takes a step the daemon began of the move this window runs; whether the reply was one.
pub(crate) fn progressed(state: &mut State, reply: &Reply) -> bool {
    if reply.event != "home_move_progress" {
        return false;
    }
    let Some(progress) = reply.parse::<HomeMoveProgressMessage>() else {
        return true;
    };
    let begun = DAEMON_STEPS
        .iter()
        .position(|s| *s == progress.step)
        .map(|i| i + 1);
    let Some(moving) = panel(state).moving.as_mut() else {
        return true;
    };
    let MoveStep::Moving(steps) = &mut moving.step else {
        return true;
    };
    if let Some(waiting) = progress.waiting {
        moving.waiting = waiting;
        moving.move_id = Some(progress.id);
    } else if let Some(begun) = begun {
        *steps = (*steps).max(begun);
        moving.move_id = Some(progress.id);
        moving.copied = progress.bytes.zip(progress.total);
        moving.waiting.clear();
    }
    true
}

/// Why the daemon refused the last machine command, or that it could not be sent.
pub(crate) fn command_error(state: &State) -> Option<&str> {
    state.window.settings.machines.command_error.as_deref()
}

fn connected(state: &State) -> bool {
    state.facts.connection == Connection::Connected
}

/// Sends a machine command, whose refusal comes back as a `command_error`; whether it left.
fn send(state: &mut State, command: &impl serde::Serialize) -> bool {
    let sent = state.daemon.send(command).is_ok();
    panel(state).command_error = (!sent).then(|| NOT_CONNECTED.to_owned());
    sent
}

fn can_add(state: &State) -> bool {
    connected(state)
        && !state
            .window
            .settings
            .machines
            .destination
            .text
            .trim()
            .is_empty()
}

fn add(state: &mut State, _tx: &mut Tx) {
    if !can_add(state) {
        return;
    }
    let machines = panel(state);
    let destination = machines.destination.text.trim().to_owned();
    let name = match machines.name.text.trim() {
        "" => destination.clone(),
        name => name.to_owned(),
    };
    let command = AddOutpostMessage {
        name: name.clone(),
        destination: destination.clone(),
        ..AddOutpostMessage::new()
    };
    let known = state
        .facts
        .outposts
        .iter()
        .any(|o| o.destination == destination);
    if send(state, &command) && !known {
        panel(state).submitted = Some((name, destination));
    }
}

fn repair(state: &mut State, id: &str) {
    send(
        state,
        &RepairOutpostMessage {
            id: id.to_owned(),
            ..RepairOutpostMessage::new()
        },
    );
}

pub(crate) fn update(state: &mut State, id: &str) {
    send(
        state,
        &UpdateOutpostMessage {
            id: id.to_owned(),
            ..UpdateOutpostMessage::new()
        },
    );
}

fn terminals(state: &State, id: &str) -> usize {
    state
        .facts
        .sessions
        .iter()
        .filter(|s| s.host.as_deref() == Some(id))
        .count()
}

fn remove(state: &mut State, id: &str) {
    let confirming = panel(state).removing.as_deref() == Some(id);
    if terminals(state, id) > 0 && !confirming {
        panel(state).removing = Some(id.to_owned());
        return;
    }
    send(
        state,
        &RemoveOutpostMessage {
            id: id.to_owned(),
            ..RemoveOutpostMessage::new()
        },
    );
    panel(state).removing = None;
}

/// Opens a terminal that connects to the outpost, then shows it in place of the dialog; a
/// refusal stays in the dialog.
fn connect_in_terminal(state: &mut State, id: &str, tx: &mut Tx) {
    panel(state).terminal_error = None;
    let id = id.to_owned();
    state.ask(
        |request_id| ConnectOutpostInTerminalMessage {
            id,
            request_id,
            ..ConnectOutpostInTerminalMessage::new()
        },
        |state, answer, tx| match answer.outcome() {
            Ok(reply) => {
                let opened = reply.parse::<ProfileActionResultMessage>();
                let tile = opened.and_then(|r| {
                    let desktop = r.desktops?.into_iter().next()?.id;
                    Some((desktop, r.pane_id?))
                });
                super::close(state, tx);
                if let Some((desktop, tile)) = tile {
                    crate::dispatch(state, Action::OpenTile { desktop, tile }, tx);
                }
            }
            Err(why) => panel(state).terminal_error = Some(why),
        },
        tx,
    );
}

fn move_answer(answer: &Answer) -> Result<HomeMove, String> {
    let result = answer
        .parse::<HomeMoveResultMessage>()
        .ok_or_else(|| "the daemon did not answer".to_owned())?;
    match (result.success, result.home_move) {
        (true, Some(home_move)) => Ok(home_move),
        _ => Err(result.error.unwrap_or_else(|| "the move failed".to_owned())),
    }
}

fn moving_to<'a>(state: &'a mut State, id: &str) -> Option<&'a mut Move> {
    panel(state).moving.as_mut().filter(|m| m.id == id)
}

/// The machine a move goes to and the checks it shows, while they show.
fn checked_move(state: &State) -> Option<(&str, &[attn_protocol::HomeMoveCheck])> {
    let moving = state.window.settings.machines.moving.as_ref()?;
    match &moving.step {
        MoveStep::Checked(checked) | MoveStep::Rechecking(checked, _) => {
            Some((moving.id.as_str(), checked.checks.as_slice()))
        }
        _ => None,
    }
}

/// The id and name of the machine whose checks show.
fn checked_machine(state: &State) -> Option<(String, String)> {
    let moving = state.window.settings.machines.moving.as_ref()?;
    checked_move(state).map(|_| (moving.id.clone(), moving.name.clone()))
}

fn machine_title(state: &State, id: &str) -> String {
    crate::machine::Machines::of(&state.facts).name(Some(id))
}

fn check_move(state: &mut State, id: &str, name: &str, tx: &mut Tx) {
    fix::forget_refusals(state);
    let machines = panel(state);
    machines.check_seq += 1;
    let seq = machines.check_seq;
    machines.told = None;
    machines.band_error = None;
    let shown = machines.moving.take().and_then(|moving| match moving.step {
        MoveStep::Checked(checked) | MoveStep::Rechecking(checked, _) if moving.id == id => {
            Some(checked)
        }
        _ => None,
    });
    machines.moving = Some(Move {
        id: id.to_owned(),
        name: name.to_owned(),
        step: match shown {
            Some(checked) => MoveStep::Rechecking(checked, seq),
            None => MoveStep::Checking(seq),
        },
        move_id: None,
        waited: false,
        copied: None,
        waiting: Vec::new(),
    });
    let machine = id.to_owned();
    let id = id.to_owned();
    state.ask(
        |request_id| HomeMoveMessage {
            machine,
            check: Some(true),
            request_id: Some(request_id),
            ..HomeMoveMessage::new()
        },
        move |state, answer, _| {
            let Some(moving) = moving_to(state, &id) else {
                return;
            };
            if !matches!(
                moving.step,
                MoveStep::Checking(current) | MoveStep::Rechecking(_, current) if current == seq
            ) {
                return;
            }
            moving.step = match move_answer(&answer) {
                Ok(checked) if checked.step == "committing" => MoveStep::Failed(format!(
                    "the move to {} didn’t finish; retry it or roll it back from its band",
                    checked.to.unwrap_or_default()
                )),
                Ok(checked) => MoveStep::Checked(checked),
                Err(why) => MoveStep::Failed(why),
            };
        },
        tx,
    );
}

fn start_move(state: &mut State, id: &str, begun: usize, tx: &mut Tx) {
    let Some(moving) = moving_to(state, id) else {
        return;
    };
    moving.step = MoveStep::Moving(begun);
    let machine = id.to_owned();
    let id = id.to_owned();
    state.ask(
        |request_id| HomeMoveMessage {
            machine,
            request_id: Some(request_id),
            ..HomeMoveMessage::new()
        },
        move |state, answer, tx| {
            if !matches!(answer, Answer::Dropped) {
                hear_move(state, &id, &answer, tx);
            }
        },
        tx,
    );
}

/// Follows the move to the machine id from the move command's answer: a committed move goes on to start the home
/// there, and any other answer stops it, and reads the latest move, which holds a move that stopped while it
/// committed.
fn hear_move(state: &mut State, id: &str, answer: &Answer, tx: &mut Tx) {
    let Some(moving) = moving_to(state, id) else {
        return;
    };
    let why = match move_answer(answer) {
        Ok(moved) if moved.step == "committed" => {
            moving.move_id = moved.id.or(moving.move_id.take());
            moving.step = MoveStep::Moving(5);
            return;
        }
        Ok(moved) if moved.step == CANCELLED => {
            panel(state).moving = None;
            return;
        }
        Ok(HomeMove { step, .. }) if matches!(step.as_str(), "checking" | "staged") => {
            STOPPED_BEFORE_COMMIT.to_owned()
        }
        Ok(HomeMove {
            error,
            step,
            checks,
            ..
        }) => error
            .or_else(|| checks.into_iter().find(|c| !c.ok).and_then(|c| c.detail))
            .unwrap_or(step),
        Err(why) => why,
    };
    moving.step = MoveStep::Stopped(why);
    read_last_move(state, tx);
}

const STOPPED_BEFORE_COMMIT: &str = "it stopped before it committed, so the home did not move";
/// The step of a move cancelled while it wrapped up the home's agents.
const CANCELLED: &str = "cancelled";

/// Ends the move this window runs once this window has the home again: its own record on this machine says how
/// it ended, a committing one shows as held, and a move with no record of its own stopped before it committed.
fn settle_move(state: &mut State, latest: &HomeMove) {
    let back = connected(state);
    let machines = panel(state);
    if matches!(machines.told, Some(Told::RollingBack)) && latest.step == "rolled-back" {
        machines.told = Some(Told::RolledBack);
    }
    let Some(moving) = machines
        .moving
        .take_if(|m| back && matches!(m.step, MoveStep::Moving(_)))
    else {
        return;
    };
    let mut moving = moving;
    if moving.move_id.is_none()
        && latest.side.as_deref() == Some("from")
        && matches!(latest.step.as_str(), "checking" | "staged" | "committing")
    {
        moving.move_id = latest.id.clone();
    }
    let ours = moving.move_id.is_some() && latest.id == moving.move_id;
    let why = match (ours, latest.step.as_str()) {
        (true, "committed" | "applied" | "done") => {
            machines.told = Some(Told::Moved { to: moving.name });
            return;
        }
        (true, "aborted" | "rolled-back") => {
            latest.error.clone().unwrap_or_else(|| latest.step.clone())
        }
        (true, "committing") => return,
        (true, _) => {
            machines.moving = Some(moving);
            return;
        }
        (false, _) => STOPPED_BEFORE_COMMIT.to_owned(),
    };
    machines.moving = Some(Move {
        step: MoveStep::Stopped(why),
        ..moving
    });
}

/// Counts the steps after the commit from this window's connection: its daemon restarts while the home starts on
/// the other machine, then dials it.
fn follow_connection(state: &mut State) {
    let after = match state.facts.connection {
        Connection::Connecting | Connection::Reconnecting { .. } => 5,
        Connection::HomeUnreachable(_) => 6,
        _ => return,
    };
    if let Some(Move {
        step: MoveStep::Moving(steps),
        ..
    }) = panel(state).moving.as_mut()
    {
        *steps = (*steps).max(after);
    }
}

fn read_last_move(state: &mut State, tx: &mut Tx) {
    state.ask_here(
        |request_id| HomeMoveStatusMessage {
            request_id: Some(request_id),
            ..HomeMoveStatusMessage::new()
        },
        |state, answer, tx| {
            let Ok(latest) = move_answer(&answer) else {
                return;
            };
            settle_move(state, &latest);
            let running = latest.side.as_deref() == Some("from")
                && matches!(latest.step.as_str(), "checking" | "staged");
            let machines = panel(state);
            let same = |m: &HomeMove| m.id == latest.id && m.step == latest.step;
            if !machines.last_move.as_ref().is_some_and(same) {
                machines.band_error = None;
            }
            machines.last_move = Some(latest);
            if running {
                await_move(state, tx);
            }
        },
        tx,
    );
}

/// Asks the daemon for the answer of the move this window runs, once that move ends, for a window that lost the
/// move command's own answer when it reconnected. One such request waits at a time.
fn await_move(state: &mut State, tx: &mut Tx) {
    let Some(moving) = panel(state)
        .moving
        .as_mut()
        .filter(|m| !m.waited && matches!(m.step, MoveStep::Moving(_)))
    else {
        return;
    };
    moving.waited = true;
    let id = moving.id.clone();
    state.ask_here(
        |request_id| HomeMoveStatusMessage {
            request_id: Some(request_id),
            wait: Some(true),
            ..HomeMoveStatusMessage::new()
        },
        move |state, answer, tx| {
            if !matches!(answer, Answer::Dropped) {
                hear_move(state, &id, &answer, tx);
            } else if let Some(moving) = moving_to(state, &id) {
                moving.waited = false;
            }
        },
        tx,
    );
}

/// The machine this one moved the home to, while that move can still be rolled back: the
/// new home has not taken over, as this machine has not bridged to it.
pub(crate) fn undoable_move(state: &State) -> Option<&str> {
    let latest = state.window.settings.machines.last_move.as_ref()?;
    let undoable = latest.side.as_deref() == Some("from")
        && matches!(latest.step.as_str(), "committed" | "applied");
    undoable.then_some(latest.to.as_deref()).flatten()
}

pub(crate) fn roll_back(state: &mut State, tx: &mut Tx) {
    panel(state).band_error = None;
    state.ask_here(
        |request_id| HomeMoveRollbackMessage {
            request_id: Some(request_id),
            ..HomeMoveRollbackMessage::new()
        },
        |state, answer, _| match move_answer(&answer) {
            Ok(latest) if latest.step == CANCELLED => {
                let machines = panel(state);
                machines.moving = None;
                machines.told = None;
                machines.last_move = Some(latest);
            }
            Ok(latest) => {
                let machines = panel(state);
                machines.moving = None;
                machines.told = Some(
                    if matches!(latest.step.as_str(), "aborted" | "rolled-back") {
                        Told::RolledBack
                    } else {
                        Told::RollingBack
                    },
                );
                machines.last_move = Some(latest);
            }
            Err(_) if matches!(answer, Answer::Dropped) => {}
            Err(why) => {
                let machines = panel(state);
                machines.command_error = Some(why.clone());
                machines.band_error = Some(why);
            }
        },
        tx,
    );
}

/// The machine a move from this one is committing to while this home holds it: the home
/// restarted before the move finished, and waits to finish it or roll it back.
fn held_move(state: &State) -> Option<&str> {
    let latest = state.window.settings.machines.last_move.as_ref()?;
    let held = latest.side.as_deref() == Some("from") && latest.step == "committing";
    held.then_some(latest.to.as_deref()).flatten()
}

/// The machine a move from this one went to, while this home rolled the move back and waits
/// for that machine to be its outpost again.
fn waiting_move(state: &State) -> Option<&str> {
    let latest = state.window.settings.machines.last_move.as_ref()?;
    let waiting = latest.side.as_deref() == Some("from")
        && latest.step == "rolled-back"
        && latest.waits_for_target == Some(true);
    waiting.then_some(latest.to.as_deref()).flatten()
}

/// Why the last try of the move this window runs failed, or the last Roll back or Stop waiting from the band.
fn move_failure(state: &State) -> Option<&str> {
    let machines = &state.window.settings.machines;
    match &machines.moving {
        _ if machines.band_error.is_some() => machines.band_error.as_deref(),
        Some(Move {
            step: MoveStep::Failed(why) | MoveStep::Stopped(why),
            ..
        }) => Some(why),
        _ => None,
    }
}

/// The move this window ran that stopped without committing, with why.
fn stopped_move(state: &State) -> Option<(&str, &str)> {
    match &state.window.settings.machines.moving {
        Some(Move {
            name,
            step: MoveStep::Stopped(why),
            ..
        }) => Some((name, why)),
        _ => None,
    }
}

/// Why the last Roll back from this window failed.
pub(crate) fn rollback_failure(state: &State) -> Option<&str> {
    state.window.settings.machines.band_error.as_deref()
}

/// Why the held move did not finish: a failure this window saw, or the error its record names.
fn held_failure(state: &State) -> Option<&str> {
    move_failure(state).or_else(|| {
        state
            .window
            .settings
            .machines
            .last_move
            .as_ref()?
            .error
            .as_deref()
    })
}

fn moving_step(state: &State) -> Option<(&Move, usize)> {
    match &state.window.settings.machines.moving {
        Some(
            moving @ Move {
                step: MoveStep::Moving(steps),
                ..
            },
        ) => Some((moving, *steps)),
        _ => None,
    }
}

/// Runs the held move again, which finishes its commit.
fn retry_move(state: &mut State, tx: &mut Tx) {
    let Some(name) = held_move(state).map(str::to_owned) else {
        return;
    };
    let id = state
        .facts
        .outposts
        .iter()
        .find(|o| o.name == name)
        .map_or_else(|| name.clone(), |o| o.id.clone());
    let move_id = state
        .window
        .settings
        .machines
        .last_move
        .as_ref()
        .and_then(|m| m.id.clone());
    let machines = panel(state);
    machines.told = None;
    machines.band_error = None;
    machines.moving = Some(Move {
        id: id.clone(),
        name,
        step: MoveStep::Moving(4),
        move_id,
        waited: false,
        copied: None,
        waiting: Vec::new(),
    });
    start_move(state, &id, 4, tx);
}

/// Fix paths on the band: the home's row in Settings → Machines, which lists them.
fn fix_paths(state: &mut State, tx: &mut Tx) {
    super::open(state, super::Section::Machines, tx);
    panel(state).chosen = Some(HOME_ROW.to_owned());
}

/// Chooses a folder on the home's machine for the path, and saves it through the path's record.
fn choose_path_folder(state: &mut State, path: &HomePath, tx: &mut Tx) {
    let purpose = crate::folders::FolderFor::HomePath {
        record: path.record.clone(),
        id: path.id.clone(),
        field: path.field.clone(),
    };
    crate::folders::choose(state, purpose, None, tx);
}

/// Saves the folder chosen for a home path; the fix list drops the row once the home pushes it again.
pub(crate) fn path_chosen(
    state: &mut State,
    (record, id, field): (String, String, String),
    folder: String,
    tx: &mut Tx,
) {
    panel(state).command_error = None;
    state.ask(
        |request_id| HomePathSetMessage {
            request_id,
            record,
            id,
            field,
            path: folder,
            ..HomePathSetMessage::new()
        },
        |state, answer, _| {
            if let Err(why) = answer.outcome() {
                panel(state).command_error = Some(why);
            }
        },
        tx,
    );
}

/// The band of the move this window runs: its step while it runs, and how it ended.
pub(crate) fn banner(state: &State, t: &Tokens, cx: &Cx<State>) -> Option<El> {
    let banner = said(state)?.details(crate::shell::opens_details(crate::shell::Band::HomeMove));
    Some(banner.build(t, cx))
}

/// The message the band shows.
pub(crate) fn identity(state: &State) -> Option<String> {
    if let Some(to) = failed_move(state) {
        return Some(format!("failed:{to}:{}", move_failure(state).unwrap_or("")));
    }
    if let Some((moving, steps)) = moving_step(state) {
        return Some(format!(
            "moving:{}:{steps}:{}",
            moving.name,
            still_waiting(moving)
        ));
    }
    if let Some(to) = held_move(state) {
        return Some(format!("held:{to}:{}", held_failure(state).unwrap_or("")));
    }
    if let Some(to) = waiting_move(state) {
        return Some(format!(
            "waiting:{to}:{}",
            move_failure(state).unwrap_or("")
        ));
    }
    if let Some((name, why)) = stopped_move(state) {
        return Some(format!("stopped:{name}:{why}"));
    }
    match state.window.settings.machines.told.as_ref()? {
        Told::Moved { to } => Some(format!("moved:{to}:{}", home_paths(state).len())),
        Told::RollingBack => Some("rolling-back".to_owned()),
        Told::RolledBack => Some("rolled-back".to_owned()),
    }
}

/// The machine a move from this one went to while its home did not start there: this machine
/// lost the home it handed over, and has not reached it since. A move this window runs is still
/// starting the home until the dial fails.
fn failed_move(state: &State) -> Option<&str> {
    let to = undoable_move(state)?;
    let away = crate::connection::lost_home(state)?;
    let starting = state
        .window
        .settings
        .machines
        .moving
        .as_ref()
        .is_some_and(|m| matches!(m.step, MoveStep::Moving(_)));
    (!starting || away.reason.is_some()).then_some(to)
}

pub(crate) fn said(state: &State) -> Option<Banner> {
    if let Some(to) = failed_move(state) {
        return Some(
            Banner::new("home-move", "Home move", BannerTone::Bad)
                .says(
                    "home-move.text",
                    format!("Move failed: {to}’s home didn’t start."),
                )
                .note(
                    "home-move.why",
                    move_failure(state)
                        .map_or_else(|| crate::connection::rollback_said(to), str::to_owned),
                )
                .action("home-move.roll-back", Button::new("Roll back"), roll_back),
        );
    }
    let machines = &state.window.settings.machines;
    let dismiss = |banner: Banner| {
        banner.dismiss("home-move.dismiss", "Dismiss", |state: &mut State| {
            panel(state).told = None;
        })
    };
    if let Some((moving, steps)) = moving_step(state) {
        let step = steps.clamp(1, STEPS);
        let note = match wrapping_up(moving) {
            true => waiting_text(still_waiting(moving)),
            false => format!(
                "{step}/{STEPS} {}",
                step_text(step, &moving.name, moving.copied)
            ),
        };
        return Some(
            Banner::new("home-move", "Home move", BannerTone::Calm)
                .says("home-move.text", format!("Moving home to {}", moving.name))
                .note("home-move.step", note),
        );
    }
    if let Some(to) = held_move(state) {
        let banner = Banner::new("home-move", "Home move", BannerTone::Bad)
            .says("home-move.text", format!("Move to {to} didn’t finish."));
        let banner = match held_failure(state) {
            Some(why) => banner.note("home-move.why", why.to_owned()),
            None => banner,
        };
        return Some(
            banner
                .action("home-move.retry", Button::new("Retry"), retry_move)
                .action("home-move.roll-back", Button::new("Roll back"), roll_back),
        );
    }
    if let Some(to) = waiting_move(state) {
        return Some(
            Banner::new("home-move", "Home move", BannerTone::Calm)
                .says(
                    "home-move.text",
                    format!("Rolled back. Waiting for {to} to rejoin as an outpost."),
                )
                .note(
                    "home-move.why",
                    move_failure(state)
                        .unwrap_or(
                            "Until then, this home runs no background jobs and no phone link.",
                        )
                        .to_owned(),
                )
                .action(
                    "home-move.stop-waiting",
                    Button::new("Stop waiting"),
                    roll_back,
                ),
        );
    }
    if let Some((name, why)) = stopped_move(state) {
        return Some(
            Banner::new("home-move", "Home move", BannerTone::Bad)
                .says("home-move.text", format!("Move to {name} failed."))
                .note("home-move.why", why.to_owned())
                .dismiss("home-move.dismiss", "Dismiss", |state: &mut State| {
                    panel(state).moving = None;
                }),
        );
    }
    Some(match machines.told.as_ref()? {
        Told::Moved { to } => {
            let banner = Banner::new("home-move", "Home move", BannerTone::Good)
                .says("home-move.text", format!("Home moved to {to}."));
            dismiss(match home_paths(state).len() {
                0 => banner,
                count => banner
                    .note("home-move.paths", paths_dont_work(count, to))
                    .action("home-move.fix-paths", Button::new("Fix paths"), fix_paths),
            })
        }
        Told::RollingBack => Banner::new("home-move", "Home move", BannerTone::Calm)
            .says("home-move.text", "Rolling back"),
        Told::RolledBack => dismiss(
            Banner::new("home-move", "Home move", BannerTone::Good).says(
                "home-move.text",
                format!("Rolled back. The home is on {}.", home_name(state)),
            ),
        ),
    })
}

/// A machine as the page lists it.
struct Row<'a> {
    id: String,
    name: String,
    this: bool,
    home: bool,
    outpost: Option<&'a OutpostInfo>,
}

/// The machines of the home: the home's machine first, then this machine, then the others.
fn rows(state: &State) -> Vec<Row<'_>> {
    let here = state.facts.machine.id.as_str();
    let mut rows = vec![match &state.facts.machine.home {
        Some(home) => Row {
            id: HOME_ROW.to_owned(),
            name: home.clone(),
            this: false,
            home: true,
            outpost: None,
        },
        None => Row {
            id: HOME_ROW.to_owned(),
            name: crate::machine::this_machine_title().to_owned(),
            this: true,
            home: true,
            outpost: None,
        },
    }];
    let mut outposts: Vec<&OutpostInfo> = state.facts.outposts.iter().collect();
    outposts.sort_by_key(|o| o.id != here);
    rows.extend(outposts.into_iter().map(|outpost| {
        let this = outpost.id == here;
        Row {
            id: outpost.id.clone(),
            name: if this {
                crate::machine::this_machine_title().to_owned()
            } else {
                outpost.name.clone()
            },
            this,
            home: false,
            outpost: Some(outpost),
        }
    }));
    rows
}

fn row_key(id: &str) -> String {
    format!("settings.machine.{id}")
}

fn chosen(state: &State) -> Option<String> {
    let rows = rows(state);
    let machines = &state.window.settings.machines;
    machines
        .chosen
        .clone()
        .filter(|id| rows.iter().any(|r| &r.id == id))
        .or_else(|| rows.first().map(|r| r.id.clone()))
}

fn choose(state: &mut State, step: isize) {
    let ids: Vec<String> = rows(state).into_iter().map(|r| r.id).collect();
    let at = chosen(state)
        .and_then(|id| ids.iter().position(|i| *i == id))
        .unwrap_or(0);
    let next = at
        .saturating_add_signed(step)
        .min(ids.len().saturating_sub(1));
    panel(state).chosen = ids.get(next).cloned();
}

/// The keys of the list: the arrows choose a row, M makes it the home, U updates it, D shows
/// its details, P changes its projects folder and G its groups.
fn list_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(id) = chosen(state) else {
        return false;
    };
    match &ev.key {
        Key::Down => choose(state, 1),
        Key::Up => choose(state, -1),
        Key::Text(typed) => match typed.as_str() {
            "j" => choose(state, 1),
            "k" => choose(state, -1),
            "m" | "M" => {
                let Some(name) = can_make_home(state, &id) else {
                    return false;
                };
                check_move(state, &id, &name, tx);
            }
            "u" | "U" => {
                let needs = state.facts.outposts.iter().any(|o| {
                    o.id == id && crate::outpost::needs_update(o, &state.facts.home_build)
                });
                if !needs || !connected(state) {
                    return false;
                }
                update(state, &id);
            }
            "d" | "D" => toggle_details(state, &id),
            "p" | "P" => {
                if !begin_projects(state, &id, tx) {
                    return false;
                }
            }
            "g" | "G" => {
                if !begin_groups(state, &id, tx) {
                    return false;
                }
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

fn toggle_details(state: &mut State, id: &str) {
    let machines = panel(state);
    machines.details = if machines.details.as_deref() == Some(id) {
        None
    } else {
        Some(id.to_owned())
    };
}

/// The name a move to the machine `id` says, when the home can move there now.
fn can_make_home(state: &State, id: &str) -> Option<String> {
    let outpost = state.facts.outposts.iter().find(|o| o.id == id)?;
    let ready = connected(state)
        && outpost.state == "connected"
        && state.window.settings.machines.moving.is_none();
    ready.then(|| machine_name(state, outpost))
}

/// What the row of the machine a move goes to shows under it: the checks, the paths that
/// change, the steps while it runs, and what can be done next.
fn move_blocks(state: &State, row: &Row, scale: f32, t: &Tokens) -> Option<(Vec<Block>, Vec<El>)> {
    let moving = state
        .window
        .settings
        .machines
        .moving
        .as_ref()
        .filter(|m| m.id == row.id)?;
    let key = format!("{}.move", row_key(&row.id));
    let part = |name: &str| format!("{key}.{name}");
    let name = moving.name.clone();
    let online = connected(state);
    let cancel = || {
        let id = row.id.clone();
        action(part("cancel"), "Cancel", false, t, move |state, tx| {
            fix::close_all(state, &id, tx);
            panel(state).moving = None;
        })
    };
    let again = |disabled: bool| {
        let (id, name) = (row.id.clone(), name.clone());
        action(
            part("again"),
            "Check again",
            !online || disabled,
            t,
            move |state, tx| {
                check_move(state, &id, &name, tx);
            },
        )
    };
    Some(match &moving.step {
        MoveStep::Checking(_) => (
            vec![Status::new(part("checking"), format!("Checking {name}…"), true).build(t)],
            vec![cancel()],
        ),
        MoveStep::Moving(_) if wrapping_up(moving) => {
            let cancel_move = action(part("cancel-move"), "Cancel move", !online, t, roll_back);
            (wrap_up(state, &key, moving, t), vec![cancel_move])
        }
        MoveStep::Moving(steps) => (
            vec![move_steps(&key, *steps, &name, moving.copied, t)],
            vec![],
        ),
        MoveStep::Failed(why) | MoveStep::Stopped(why) => (
            vec![Notice::error(part("failed"), format!("Move failed: {why}")).build(t)],
            vec![again(false), cancel()],
        ),
        MoveStep::Checked(checked) | MoveStep::Rechecking(checked, _) => {
            let rechecking = matches!(moving.step, MoveStep::Rechecking(_, _));
            let mut under = vec![checks(state, &row.id, &key, checked, rechecking, scale, t)];
            under.extend(moving_agents(state, &key, checked, &name, t));
            if !checked.paths.is_empty() {
                under.push(paths_on(&key, &name, &checked.paths, t));
            }
            if checked.sleeps == Some(true) {
                under.push(
                    Notice::warn(
                        part("sleeps"),
                        format!("While {name} sleeps, the home is down."),
                    )
                    .build(t),
                );
            }
            let ready = checked.step == "checked" && !rechecking;
            let id = row.id.clone();
            let go = Button::new(format!("Move home to {name}"))
                .look(Look::Primary)
                .size(Size::Compact)
                .disabled(!online || !ready)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| start_move(state, &id, 0, tx))
                .build(t)
                .key(part("go"));
            (under, vec![go.into(), again(rechecking), cancel()])
        }
    })
}

/// Whether the move waits on the home's agents before its first step.
fn wrapping_up(moving: &Move) -> bool {
    matches!(moving.step, MoveStep::Moving(0)) && !moving.waiting.is_empty()
}

/// Whether the move still waits for the agent: a crew member that has not closed, or a run that has not ended.
fn waits_for(agent: &HomeMoveAgent) -> bool {
    matches!(
        agent.state.as_str(),
        "in_session" | "writing_letter" | "running"
    )
}

fn still_waiting(moving: &Move) -> usize {
    moving.waiting.iter().filter(|a| waits_for(a)).count()
}

fn waiting_text(waiting: usize) -> String {
    match waiting {
        0 => "its agents have wrapped up".to_owned(),
        1 => "waiting for 1 agent to finish".to_owned(),
        n => format!("waiting for {n} agents to finish"),
    }
}

/// How long a run has worked, as its row says it.
fn running_for(agent: &HomeMoveAgent, now_ms: i64) -> String {
    match agent
        .since
        .as_deref()
        .map(|since| crate::garden::model::short_age(since, now_ms))
    {
        Some(age) if !age.is_empty() && age != "now" => format!("Running for {age}."),
        _ => "Running.".to_owned(),
    }
}

/// The agents a checked move wraps up before it moves, and what it does with each.
fn moving_agents(state: &State, key: &str, checked: &HomeMove, to: &str, t: &Tokens) -> Vec<Block> {
    let Some(agents) = checked.agents.as_ref().filter(|a| !a.is_empty()) else {
        return Vec::new();
    };
    let now = state.window.now_ms;
    let rows = agents.iter().map(|agent| {
        ListRow::new(
            format!("{key}.agents.{}", agent.session_id),
            agent.name.clone(),
        )
        .wrap()
        .title(agent.name.clone())
        .subtitle(checked_agent_text(agent, to, now), t)
        .build(t)
    });
    vec![
        List::new(format!("{key}.agents"), "Agents that move with the home")
            .heading()
            .card()
            .rows(rows)
            .build(t),
        Prose::hint(
            format!("{key}.agents.hint"),
            "Until the move ends, no automation starts a run and no crew member starts. Your other sessions keep running where they are.",
        )
        .build(t),
    ]
}

/// What a checked move does with the agent.
fn checked_agent_text(agent: &HomeMoveAgent, to: &str, now_ms: i64) -> String {
    const CLOSES: &str = "In session. It writes its letter and closes";
    match agent.kind.as_str() {
        "automation" => format!(
            "{} The move waits for it to finish.",
            running_for(agent, now_ms)
        ),
        _ if agent.chief == Some(true) => format!("{CLOSES}, then starts again on {to}."),
        _ => format!("{CLOSES}, and stays closed until you start it."),
    }
}

/// The move while it waits for the home's agents: each agent, how it stands, and how to reach it.
fn wrap_up(state: &State, key: &str, moving: &Move, t: &Tokens) -> Vec<Block> {
    let waiting = still_waiting(moving);
    let said = format!("Moving home to {} · {}", moving.name, waiting_text(waiting));
    let now = state.window.now_ms;
    let rows = moving
        .waiting
        .iter()
        .map(|agent| wrap_up_row(key, agent, now, t));
    vec![
        Status::new(format!("{key}.wrap-up"), said, waiting > 0).build(t),
        List::new(format!("{key}.waiting"), "Agents the move waits for")
            .card()
            .rows(rows)
            .build(t),
        Prose::hint(
            format!("{key}.wrap-up.hint"),
            "Then the move runs its six steps. Until it ends, no automation starts a run and no crew member starts.",
        )
        .build(t),
    ]
}

fn wrap_up_row(key: &str, agent: &HomeMoveAgent, now_ms: i64, t: &Tokens) -> El {
    let part = |name: &str| format!("{key}.waiting.{}.{name}", agent.session_id);
    let said = match agent.state.as_str() {
        "closed" => "Wrote its letter and closed.".to_owned(),
        "finished" => "Finished.".to_owned(),
        "stopped" => "Stopped. The Chief checks whether it needs to run again.".to_owned(),
        "writing_letter" => "Writing its letter.".to_owned(),
        "in_session" => "In session.".to_owned(),
        _ => format!(
            "{} Stopping ends this run, and the Chief then checks whether it needs to run again.",
            running_for(agent, now_ms)
        ),
    };
    let waits = waits_for(agent);
    let (mark, ink) = if waits {
        ("…", t.text_primary)
    } else {
        ("✓", t.success)
    };
    let mut controls: Vec<El> = Vec::new();
    if waits {
        let session = agent.session_id.clone();
        controls.push(action(part("open"), "Open", false, t, move |state, tx| {
            super::close(state, tx);
            crate::dispatch(
                state,
                Action::OpenAgent {
                    session: session.clone(),
                },
                tx,
            );
        }));
    }
    if agent.state == "running" {
        let session = agent.session_id.clone();
        controls.push(action(
            part("stop"),
            "Stop run",
            false,
            t,
            move |state, _| {
                stop_run(state, &session);
            },
        ));
    }
    ListRow::new(part("row"), agent.name.clone())
        .wrap()
        .lead(words(mark, Type::Body, ink))
        .title(agent.name.clone())
        .subtitle(said, t)
        .controls(controls, Reveal::Always)
        .build(t)
}

/// Ends an automation run's session as closing it anywhere else does; the move then goes on without it.
fn stop_run(state: &mut State, session: &str) {
    send(
        state,
        &UnregisterMessage {
            id: session.to_owned(),
            ..UnregisterMessage::new()
        },
    );
}

fn move_steps(
    key: &str,
    steps: usize,
    name: &str,
    copied: Option<(i64, i64)>,
    t: &Tokens,
) -> Block {
    let lines = (1..=STEPS).map(|step| {
        let (mark, color, label) = match step.cmp(&steps.max(1)) {
            std::cmp::Ordering::Less => ("✓", t.text_secondary, step_label(step, name)),
            std::cmp::Ordering::Equal => ("…", t.text_primary, step_text(step, name, copied)),
            std::cmp::Ordering::Greater => ("○", t.text_tertiary, step_label(step, name)),
        };
        let said = format!("{mark} {label}");
        words(said.clone(), Type::Small, color)
            .key(format!("{key}.step.{step}"))
            .label(said)
    });
    Block::custom(
        format!("{key}.steps.block"),
        Stack::tight()
            .key(format!("{key}.steps"))
            .role("status")
            .children(lines),
    )
}

fn paths_dont_work(count: usize, on: &str) -> String {
    match count {
        1 => format!("1 path doesn’t work on {on} yet."),
        count => format!("{count} paths don’t work on {on} yet."),
    }
}

/// What a home path is to its record, as a row names it: the record, then the field.
fn path_label(path: &HomePath) -> String {
    let field = match (path.record.as_str(), path.field.as_str()) {
        ("crew", "home_dir") => "home folder",
        ("crew", "cwd") => "launch folder",
        ("crew", _) => "context folder",
        (_, "location.path") => "folder",
        (_, "launch.executable") => "agent program",
        _ => "clones folder",
    };
    format!("{} · {field}", path.name)
}

/// A home path's row: what it is, where it points, the repository it was a clone of, and what breaks.
fn path_row(key: String, path: &HomePath, asked: Option<El>, end: Vec<El>, t: &Tokens) -> El {
    let label = path_label(path);
    let place = Inline::tight()
        .child(
            words(path.path.clone(), Type::Mono, t.text_secondary)
                .key(format!("{key}.path"))
                .wrap_anywhere()
                .shrink()
                .min_w(0.0),
        )
        .children(path.remote.clone().map(|remote| {
            words(remote, Type::Small, t.text_tertiary).key(format!("{key}.remote"))
        }));
    Inline::loose()
        .w_full()
        .key(key.clone())
        .child(
            words(label.clone(), Type::Body, t.text_primary)
                .key(format!("{key}.name"))
                .label(label),
        )
        .child(
            Stack::tight()
                .grow(1.0)
                .min_w(0.0)
                .child(place)
                .child(
                    words(path.effect.clone(), Type::Small, t.text_tertiary)
                        .key(format!("{key}.effect"))
                        .wrap(),
                )
                .children(asked),
        )
        .children(end)
}

/// The move's check of the home's paths on the machine it goes to: the ones that follow to its copy of the Notebook,
/// the ones it has as they are, and the ones that won't work there.
fn paths_on(key: &str, name: &str, paths: &[HomePath], t: &Tokens) -> Block {
    let group = |state: &'static str| paths.iter().filter(move |p| p.state == state);
    let summary = |state: &'static str, said: String| {
        let names: Vec<&str> = group(state).fold(Vec::new(), |mut names, p| {
            if !names.contains(&p.name.as_str()) {
                names.push(p.name.as_str());
            }
            names
        });
        let count = group(state).count();
        (count > 0).then(|| {
            let said = format!("✓ {count} {said} · {}", names.join(", "));
            words(said.clone(), Type::Small, t.text_secondary)
                .key(format!("{key}.paths.{state}"))
                .label(said)
                .wrap()
        })
    };
    let missing: Vec<&HomePath> = group("missing").collect();
    let warned = (!missing.is_empty()).then(|| {
        let said = match missing.len() {
            1 => format!("⚠ 1 won’t work on {name} until you fix it"),
            count => format!("⚠ {count} won’t work on {name} until you fix them"),
        };
        words(said.clone(), Type::Name, t.warning)
            .key(format!("{key}.paths.missing"))
            .label(said)
            .role("alert")
            .wrap()
    });
    let rows = missing.iter().enumerate().map(|(i, path)| {
        path_row(
            format!("{key}.paths.missing.{i}"),
            path,
            None,
            Vec::new(),
            t,
        )
    });
    let hint = (!missing.is_empty()).then(|| {
        words(
            "You fix these after the move.",
            Type::Small,
            t.text_tertiary,
        )
        .key(format!("{key}.paths.hint"))
    });
    Block::custom(
        format!("{key}.paths.block"),
        Stack::tight()
            .key(format!("{key}.paths"))
            .role("status")
            .child(
                words(format!("Paths on {name}"), Type::Label, t.text_tertiary)
                    .key(format!("{key}.paths.title")),
            )
            .children(summary(
                "follows",
                format!("follow to {name}’s copy of the Notebook"),
            ))
            .children(summary("same", format!("work on {name} as they are")))
            .children(warned)
            .children(rows)
            .children(hint),
    )
}

/// The home's paths that don't work on its machine, under its row, each with a way to choose another folder.
fn fix_list(state: &State, key: &str, t: &Tokens) -> Option<Block> {
    let paths = home_paths(state);
    if paths.is_empty() {
        return None;
    }
    let online = connected(state);
    let title = format!(
        "Paths that don’t work on {} · {}",
        home_name(state),
        paths.len()
    );
    let fixing = agent::seed(state).map(|seed| agent::tender(seed));
    let rows = paths.iter().enumerate().map(|(i, path)| {
        let row = format!("{key}.fix.{i}");
        let ask = agent::ask_on(state, path);
        let asked = ask
            .zip(fixing.as_deref())
            .map(|(ask, tender)| agent::asked(&row, tender, ask, t));
        let answer = ask.map(|ask| agent::answer(format!("{row}.answer"), ask, t));
        let choose = (path.field != "launch.executable").then(|| {
            let path = path.clone();
            action(
                format!("{row}.choose"),
                "Choose folder…",
                !online,
                t,
                move |state, tx| {
                    choose_path_folder(state, &path, tx);
                },
            )
        });
        path_row(
            row,
            path,
            asked,
            answer.into_iter().chain(choose).collect(),
            t,
        )
    });
    let again = action(
        format!("{key}.fix.again"),
        "Check again",
        !online,
        t,
        |state, _| {
            read_home_paths(state);
        },
    );
    Some(Block::custom(
        format!("{key}.fix.block"),
        Stack::tight()
            .key(format!("{key}.fix"))
            .role("status")
            .children(agent::line(state, key, paths, t))
            .child(
                words(title.clone(), Type::Label, t.text_tertiary)
                    .key(format!("{key}.fix.title"))
                    .label(title),
            )
            .children(rows)
            .child(
                Inline::loose()
                    .w_full()
                    .children(agent::trigger(state, key, !online, t))
                    .child(again)
                    .child(
                        words(
                            "A row clears as soon as its path works, whoever fixed it.",
                            Type::Small,
                            t.text_tertiary,
                        )
                        .key(format!("{key}.fix.hint"))
                        .wrap()
                        .shrink()
                        .min_w(0.0),
                    ),
            ),
    ))
}

fn checks(
    state: &State,
    machine: &str,
    key: &str,
    checked: &HomeMove,
    rechecking: bool,
    scale: f32,
    t: &Tokens,
) -> Block {
    let passed = checked.checks.iter().filter(|c| c.ok).count();
    let noun = if passed == 1 { "check" } else { "checks" };
    let summary = match rechecking {
        true => format!("✓ {passed} {noun} passed · Checking again…"),
        false => format!("✓ {passed} {noun} passed"),
    };
    let failed = checked.checks.iter().filter(|c| !c.ok).map(|c| {
        let said = match c.detail.as_deref() {
            Some(detail) => format!("✗ {}: {detail}", c.name),
            None => format!("✗ {}", c.name),
        };
        let line = words(said.clone(), Type::Small, t.warning)
            .key(format!("{key}.check.{}", c.name))
            .label(said)
            .role("alert")
            .wrap();
        let Some((open, shell)) = fix::under(state, machine, key, c, scale, t) else {
            return line;
        };
        Stack::tight()
            .w_full()
            .child(
                Inline::loose()
                    .w_full()
                    .child(line.grow(1.0).min_w(0.0))
                    .children(open),
            )
            .children(shell)
    });
    Block::custom(
        format!("{key}.checks.block"),
        Stack::tight()
            .key(format!("{key}.checks"))
            .role("status")
            .child(
                words(summary.clone(), Type::Small, t.text_tertiary)
                    .key(format!("{key}.checks.passed"))
                    .label(summary),
            )
            .children(failed),
    )
}

/// The machine's name as this window says it: this Mac (or this machine) for the machine the
/// window runs on.
fn machine_name(state: &State, outpost: &OutpostInfo) -> String {
    if outpost.id == state.facts.machine.id {
        crate::machine::this_machine().to_owned()
    } else {
        outpost.name.clone()
    }
}

/// The machine that runs the home, as this window names it.
fn home_name(state: &State) -> String {
    match &state.facts.machine.home {
        Some(home) => home.clone(),
        None => crate::machine::this_machine().to_owned(),
    }
}

fn state_tone(state: &str) -> Tone {
    match state {
        "connected" => Tone::Good,
        "stalled" | "moving" | "connecting" => Tone::Warn,
        _ => Tone::Bad,
    }
}

fn timestamp(at: &str) -> String {
    crate::sidebar::queue::epoch_ms(at).map_or_else(|| at.to_owned(), crate::calendar::date_time)
}

fn notebook_text(notebook: &OutpostNotebook) -> String {
    if notebook.state == "error" {
        return format!(
            "Notebook sync error: {}",
            notebook.error.as_deref().unwrap_or_default()
        );
    }
    let bytes = notebook.need_bytes.unwrap_or(0);
    let items = notebook.need_items.unwrap_or(0);
    let label = match notebook.state.as_str() {
        "first_sync" => "first sync",
        "syncing" => "syncing",
        "in_sync" => "in sync",
        other => other,
    };
    if bytes <= 0 && items <= 0 {
        return format!("Notebook: {label}");
    }
    let noun = if items == 1 { "item" } else { "items" };
    format!(
        "Notebook: {label} · {} and {items} {noun} left",
        bytes_text(bytes)
    )
}

pub(crate) fn bytes_text(bytes: i64) -> String {
    const KB: i64 = 1024;
    let (unit, divisor) = match bytes {
        b if b >= KB * KB * KB => ("GB", KB * KB * KB),
        b if b >= KB * KB => ("MB", KB * KB),
        b if b >= KB => ("kB", KB),
        _ => ("B", 1),
    };
    if divisor == 1 {
        format!("{bytes} {unit}")
    } else {
        format!("{:.1} {unit}", bytes as f64 / divisor as f64)
    }
}

/// What an outpost's Notebook is doing, and what it kept aside, as lines under its row.
fn notebook(key: &str, notebook: &OutpostNotebook, t: &Tokens) -> Block {
    let said = notebook_text(notebook);
    let line = |key: String, said: String, alert: bool| {
        let ink = if alert { t.warning } else { t.text_tertiary };
        let line = words(said.clone(), Type::Small, ink)
            .key(key)
            .label(said)
            .wrap();
        if alert { line.role("alert") } else { line }
    };
    let conflicts = notebook.conflicts.unwrap_or(0);
    Block::custom(
        format!("{key}.notebook.block"),
        Stack::tight()
            .key(format!("{key}.notebook"))
            .role("status")
            .child(line(
                format!("{key}.notebook.state"),
                said,
                notebook.state == "error",
            ))
            .children((conflicts > 0).then(|| {
                let copies = if conflicts == 1 { "copy" } else { "copies" };
                line(
                    format!("{key}.notebook.conflicts"),
                    format!("{conflicts} conflict {copies}"),
                    true,
                )
            }))
            .children(notebook.previous_root.as_ref().map(|root| {
                line(
                    format!("{key}.notebook.previous"),
                    format!("Previous folder saved at {root}"),
                    false,
                )
            })),
    )
}

fn action(
    key: String,
    label: impl Into<attn_ui::system::Said>,
    disabled: bool,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    Button::new(label)
        .size(Size::Compact)
        .disabled(disabled)
        .on_press_tx(press)
        .build(t)
        .key(key)
        .into()
}

/// The state a row's tag says: the outpost's own, or for the home and this machine, whether
/// this window has the home.
fn row_state(state: &State, row: &Row) -> String {
    let moving = state
        .window
        .settings
        .machines
        .moving
        .as_ref()
        .is_some_and(|m| m.id == row.id && matches!(m.step, MoveStep::Moving(_)));
    if moving {
        return "moving".to_owned();
    }
    if let Some(outpost) = row.outpost {
        return outpost.state.clone();
    }
    match state.facts.connection {
        Connection::Connected => "connected",
        Connection::HomeUnreachable(_) => "unreachable",
        _ => "connecting",
    }
    .to_owned()
}

/// The one line a row says after its tags.
fn status_line(state: &State, row: &Row) -> Option<String> {
    let moving = state.window.settings.machines.moving.as_ref();
    if let Some(moving) = moving.filter(|m| m.id == row.id) {
        return Some(match &moving.step {
            MoveStep::Checking(_) => "checking".to_owned(),
            MoveStep::Checked(_) | MoveStep::Rechecking(_, _) => "checked".to_owned(),
            MoveStep::Moving(_) if wrapping_up(moving) => "wrapping up agents".to_owned(),
            MoveStep::Moving(steps) => {
                step_label((*steps).clamp(1, STEPS), &moving.name).to_lowercase()
            }
            MoveStep::Failed(_) | MoveStep::Stopped(_) => "move failed".to_owned(),
        });
    }
    let version = |build: &str| build.split_whitespace().next().map(str::to_owned);
    let Some(outpost) = row.outpost else {
        return version(&state.facts.home_build).filter(|_| row.home && row.this);
    };
    let run = state.facts.update_run.as_ref().as_ref();
    let step = run
        .filter(|run| crate::update_run::is_open(run))
        .into_iter()
        .flat_map(|run| run.outposts.iter())
        .chain(run.into_iter().flat_map(crate::update_run::failed_outposts))
        .find(|o| o.id == outpost.id)
        .map(|o| crate::update_run::outpost_step(o).to_owned());
    step.or_else(|| crate::outpost::update_text(outpost).map(|said| said.to_string()))
        .or_else(|| outpost.last_error.clone().filter(|e| !e.is_empty()))
        .or_else(|| outpost.build.as_deref().and_then(version))
}

/// What a row's details hold: everything the row does not say.
fn details(state: &State, row: &Row, t: &Tokens) -> Vec<Block> {
    let mut under: Vec<Block> = projects(state, row, t).into_iter().collect();
    under.extend(groups(state, row, t));
    under.extend(machine_details(state, row, t));
    under
}

fn machine_details(state: &State, row: &Row, t: &Tokens) -> Vec<Block> {
    let key = row_key(&row.id);
    let part = |name: &str| format!("{key}.{name}");
    let Some(outpost) = row.outpost else {
        let build = state.facts.home_build.clone();
        let facts = Facts::new(part("details"));
        let facts = if build.is_empty() {
            facts
        } else {
            facts.code(part("build"), "Build", build)
        };
        return vec![facts.build(t)];
    };
    let mut facts = Facts::new(part("details"));
    if outpost.dials_home != Some(true) {
        facts = facts.fact(
            part("destination"),
            "ssh destination",
            outpost.destination.clone(),
        );
    }
    let mut facts = facts
        .fact(part("since"), "Since", timestamp(&outpost.state_since))
        .code(
            part("build"),
            "Build",
            outpost
                .build
                .clone()
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "Not yet known".into()),
        );
    if outpost.host_missing == Some(true) {
        facts = facts.fact(part("host"), "Shared terminal host", "Not installed");
    }
    if let Some(daemon) = outpost.daemon_id.clone().filter(|d| !d.is_empty()) {
        facts = facts.code(part("daemon"), "Daemon", daemon);
    }
    if let Some(fingerprint) = outpost
        .host_key_fingerprint
        .clone()
        .filter(|f| !f.is_empty())
    {
        facts = facts.code(part("host-key"), "Host key", fingerprint);
    }
    let mut under = vec![facts.build(t)];
    if let Some(error) = outpost.last_error.clone().filter(|e| !e.is_empty()) {
        under.push(Notice::warn(part("error.text"), error).build(t));
        under.extend(
            outpost
                .last_error_at
                .as_deref()
                .map(|at| Prose::hint(part("error"), format!("At {}", timestamp(at))).build(t)),
        );
    }
    if let Some(nb) = &outpost.notebook {
        under.push(notebook(&key, nb, t));
    }
    if !row.this {
        under.push(
            Prose::hint(
                part("explain"),
                if outpost.dials_home == Some(true) {
                    "It dials this home, which never reaches it by ssh. Remove closes its terminals and its bridge, and the machine leaves this home at its next dial. Its binary, data and Notebook stay."
                } else {
                    "Re-pair forgets the pinned host key and daemon identity, then connects again. Remove closes its terminals, releases its enrollment and stops its daemon over ssh. Its binary, data and Notebook stay."
                },
            )
            .build(t),
        );
    }
    under
}

fn projects_shown(state: &State) -> bool {
    crate::setting::on(&state.facts.settings, RESOLVER)
}

/// The machine's own projects folder as the home knows it; none while it is unset there.
fn projects_folder(state: &State, row: &Row) -> Option<String> {
    match row.outpost {
        Some(outpost) => outpost.projects_directory.clone(),
        None => state.facts.settings.get(PROJECTS).cloned(),
    }
    .filter(|folder| !folder.trim().is_empty() && folder != DEFAULT_PROJECTS)
}

/// Whether the machine's projects folder can change now: a Checked machine setting is checked
/// on its machine, so that machine must be connected.
fn projects_editable(state: &State, row: &Row) -> bool {
    projects_shown(state)
        && connected(state)
        && row
            .outpost
            .is_none_or(|outpost| outpost.state == "connected")
}

fn begin_projects(state: &mut State, id: &str, tx: &mut Tx) -> bool {
    let Some(row) = rows(state).into_iter().find(|r| r.id == id) else {
        return false;
    };
    if !projects_editable(state, &row) {
        return false;
    }
    let folder = projects_folder(state, &row).unwrap_or_else(|| DEFAULT_PROJECTS.to_owned());
    begin_edit(state, id, PROJECTS_SLOT, folder, "projects", tx);
    true
}

/// Where a row's in-place change is kept: its projects folder's, or its groups'.
type Slot = fn(&mut Machines) -> &mut Option<RowEdit>;
const PROJECTS_SLOT: Slot = |machines| &mut machines.projects;
const GROUPS_SLOT: Slot = |machines| &mut machines.groups;

/// Opens row `id`'s field for `slot`, holding `value` selected, and closes any other.
fn begin_edit(state: &mut State, id: &str, slot: Slot, value: String, part: &str, tx: &mut Tx) {
    let mut edit = TextEdit::new(value.clone());
    edit.set_selection(0, value.len());
    let machines = panel(state);
    machines.details = Some(id.to_owned());
    machines.projects = None;
    machines.groups = None;
    *slot(machines) = Some(RowEdit {
        row: id.to_owned(),
        edit,
        saving: false,
        error: None,
    });
    tx.focus(format!("{}.{part}.field", row_key(id)), true);
}

fn cancel_edit(state: &mut State, slot: Slot, tx: &mut Tx) {
    if let Some(edit) = slot(panel(state)).take() {
        tx.focus(row_key(&edit.row), false);
    }
}

/// The edit in `slot` begins saving, unless it already is: its row and what it holds.
fn start_saving(state: &mut State, slot: Slot) -> Option<(String, String)> {
    let edit = slot(panel(state)).as_mut().filter(|e| !e.saving)?;
    edit.saving = true;
    edit.error = None;
    Some((edit.row.clone(), edit.edit.text.trim().to_owned()))
}

/// Closes the field in `slot` once its change is saved, or keeps it with why it was refused.
fn saved(state: &mut State, slot: Slot, answer: Answer, tx: &mut Tx) {
    match answer.outcome() {
        Ok(_) => cancel_edit(state, slot, tx),
        Err(why) => {
            if let Some(edit) = slot(panel(state)).as_mut() {
                edit.saving = false;
                edit.error = Some(why);
            }
        }
    }
}

/// Saves the draft on the machine its row names: the home's own row as the home's, any other
/// through the home to that machine.
fn submit_projects(state: &mut State, tx: &mut Tx) {
    let Some((row, value)) = start_saving(state, PROJECTS_SLOT) else {
        return;
    };
    let machine = (row != HOME_ROW).then_some(row);
    state.ask(
        |request_id| SetSettingMessage {
            request_id: Some(request_id),
            key: PROJECTS.to_owned(),
            value,
            machine,
            ..SetSettingMessage::new()
        },
        |state, answer, tx| saved(state, PROJECTS_SLOT, answer, tx),
        tx,
    );
}

/// The field that changes what `slot` holds for its row, with why the last change was refused.
fn edit_field(
    key: &str,
    part: &str,
    (title, label): (&'static str, String),
    edit: &RowEdit,
    slot: Slot,
    submit: fn(&mut State, &mut Tx),
    t: &Tokens,
) -> Block {
    let field = format!("{key}.{part}.field");
    let input = TextInput::new(&edit.edit)
        .key(field.clone())
        .label(label)
        .on_edit(move |state: &mut State| {
            &mut slot(panel(state))
                .as_mut()
                .expect("the field shows only while it changes")
                .edit
        })
        .on_submit(submit)
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key != Key::Escape {
                return false;
            }
            if slot(panel(state)).as_ref().is_some_and(|e| !e.saving) {
                cancel_edit(state, slot, tx);
            }
            true
        });
    let state_of = if edit.saving {
        FieldState::Disabled
    } else {
        FieldState::failed_if(edit.error.is_some())
    };
    Field::new(field, title)
        .control(line_box(input, state_of, t))
        .refusal(
            edit.error
                .as_ref()
                .map(|why| Refusal::new(format!("{key}.{part}.error"), why.clone()).build(t)),
        )
        .build(t)
}

/// The machine's projects folder, while the repository resolver is on: the field that changes
/// it, or its value with how to change it.
fn projects(state: &State, row: &Row, t: &Tokens) -> Option<Block> {
    if !projects_shown(state) {
        return None;
    }
    let key = row_key(&row.id);
    let part = |name: &str| format!("{key}.{name}");
    if let Some(edit) = state
        .window
        .settings
        .machines
        .projects
        .as_ref()
        .filter(|e| e.row == row.id)
    {
        return Some(edit_field(
            &key,
            "projects",
            (
                "Projects folder",
                format!("Projects folder on {}", row.name),
            ),
            edit,
            PROJECTS_SLOT,
            submit_projects,
            t,
        ));
    }
    let folder = projects_folder(state, row);
    let shown = folder
        .clone()
        .unwrap_or_else(|| DEFAULT_PROJECTS.to_owned());
    let mut value = Inline::tight().child(
        words(shown.clone(), Type::Body, t.text_primary)
            .key(part("projects.value"))
            .label(shown)
            .wrap_anywhere()
            .shrink()
            .min_w(0.0),
    );
    if folder.is_none() {
        value = value.child(El::from(tag(
            part("projects.default"),
            "default",
            Tone::Neutral,
            t,
        )));
    }
    value = if projects_editable(state, row) {
        let id = row.id.clone();
        value.child(El::from(
            Button::new("Change")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    begin_projects(state, &id, tx);
                })
                .build(t)
                .key(part("projects.change")),
        ))
    } else {
        let why = format!("Changes once {} connects.", row.name);
        value.child(
            words(why.clone(), Type::Small, t.text_tertiary)
                .key(part("projects.away"))
                .label(why)
                .wrap_anywhere()
                .shrink()
                .min_w(0.0),
        )
    };
    let facts =
        Facts::new(part("projects")).control(part("projects.fact"), "Projects folder", value);
    Some(
        match clones(state, row, t) {
            Some(clones) => facts.control(part("clones.fact"), "Clones", clones),
            None => facts,
        }
        .build(t),
    )
}

/// The machine's last clone scan: how many it listed and how long it took, marked when the
/// launcher would not have waited for it.
fn clones(state: &State, row: &Row, t: &Tokens) -> Option<El> {
    let key = row_key(&row.id);
    let card = crate::machines::card_of_row(&state.window.machines, &row.id, row.home)?;
    let clones = card.clones.as_ref()?;
    let said = format!(
        "{} {} · last scan {}",
        clones.count,
        if clones.count == 1 { "clone" } else { "clones" },
        scan_time(clones.took_ms)
    );
    let mut value = Inline::tight().child(
        words(said.clone(), Type::Body, t.text_primary)
            .key(format!("{key}.clones.value"))
            .label(said)
            .shrink()
            .min_w(0.0),
    );
    if clones.slow {
        value = value.child(El::from(tag(
            format!("{key}.clones.slow"),
            "slow scan",
            Tone::Warn,
            t,
        )));
    }
    Some(value)
}

fn scan_time(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

fn groups_shown(state: &State) -> bool {
    crate::routing::shown(&state.facts)
}

/// The groups the person put the machine in, for delegation routing.
fn groups_of<'a>(state: &'a State, row: &Row<'a>) -> &'a [String] {
    match row.outpost {
        Some(outpost) => outpost.groups.as_deref().unwrap_or_default(),
        None => &state.facts.home_groups,
    }
}

fn group_tags(key: &str, groups: &[String], t: &Tokens) -> Vec<El> {
    groups
        .iter()
        .map(|group| {
            El::from(tag(
                format!("{key}.group.{}", group.to_lowercase()),
                group,
                Tone::Neutral,
                t,
            ))
        })
        .collect()
}

fn begin_groups(state: &mut State, id: &str, tx: &mut Tx) -> bool {
    if !groups_shown(state) || !connected(state) {
        return false;
    }
    let Some(groups) = rows(state)
        .iter()
        .find(|r| r.id == id)
        .map(|row| groups_of(state, row).join(", "))
    else {
        return false;
    };
    begin_edit(state, id, GROUPS_SLOT, groups, "groups", tx);
    true
}

/// Replaces the machine's groups with the comma-separated draft; an empty draft clears them.
fn submit_groups(state: &mut State, tx: &mut Tx) {
    let Some((machine, draft)) = start_saving(state, GROUPS_SLOT) else {
        return;
    };
    let groups: Vec<String> = draft
        .split(',')
        .map(str::trim)
        .filter(|group| !group.is_empty())
        .map(str::to_owned)
        .collect();
    state.ask(
        |request_id| SetMachineGroupsMessage {
            request_id,
            machine,
            groups,
            ..SetMachineGroupsMessage::new()
        },
        |state, answer, tx| saved(state, GROUPS_SLOT, answer, tx),
        tx,
    );
}

/// The machine's groups, while delegation routing shows: the field that changes them, or the
/// groups with how to change them.
fn groups(state: &State, row: &Row, t: &Tokens) -> Option<Block> {
    if !groups_shown(state) {
        return None;
    }
    let key = row_key(&row.id);
    let part = |name: &str| format!("{key}.{name}");
    if let Some(edit) = state
        .window
        .settings
        .machines
        .groups
        .as_ref()
        .filter(|e| e.row == row.id)
    {
        return Some(edit_field(
            &key,
            "groups",
            (
                "Groups",
                format!("Groups of {}, separated by commas", row.name),
            ),
            edit,
            GROUPS_SLOT,
            submit_groups,
            t,
        ));
    }
    let groups = groups_of(state, row);
    let mut value = Inline::tight().children(group_tags(&part("groups"), groups, t));
    if groups.is_empty() {
        value = value.child(words("None", Type::Body, t.text_tertiary).key(part("groups.none")));
    }
    if connected(state) {
        let id = row.id.clone();
        value = value.child(El::from(
            Button::new("Change")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    begin_groups(state, &id, tx);
                })
                .build(t)
                .key(part("groups.change")),
        ));
    }
    Some(
        Facts::new(part("groups"))
            .control(part("groups.fact"), "Groups", value)
            .build(t),
    )
}

/// The buttons of the chosen row.
fn actions(state: &State, row: &Row, t: &Tokens) -> Vec<El> {
    let page = &state.window.settings.machines;
    let online = connected(state);
    let key = row_key(&row.id);
    let part = |name: &str| format!("{key}.{name}");
    let id = row.id.clone();
    let mut actions: Vec<El> = Vec::new();
    if let Some(name) = can_make_home(state, &id) {
        let id = id.clone();
        actions.push(action(
            part("move"),
            "Make home",
            false,
            t,
            move |state, tx| check_move(state, &id, &name, tx),
        ));
    }
    let run = state.facts.update_run.as_ref().as_ref();
    if let Some(outpost) = row.outpost {
        if crate::outpost::needs_update(outpost, &state.facts.home_build) {
            let busy = crate::outpost::updating(outpost);
            let label = if busy {
                "Updating…"
            } else if outpost.host_missing == Some(true) {
                "Install shared terminal host"
            } else {
                "Update"
            };
            let id = id.clone();
            actions.push(action(
                part("update-build"),
                label,
                !online || busy,
                t,
                move |state, _| update(state, &id),
            ));
        }
        if run.is_some_and(|run| {
            crate::update_run::failed_outposts(run)
                .iter()
                .any(|o| o.id == id)
        }) {
            let id = id.clone();
            actions.push(action(
                part("without"),
                "Update without it",
                !online,
                t,
                move |state, tx| crate::update_run::start(state, Some(vec![id.clone()]), tx),
            ));
        }
        if outpost.state == "refused" && outpost.connectable == Some(true) {
            let id = id.clone();
            actions.push(action(
                part("connect"),
                "Connect in a terminal",
                !online,
                t,
                move |state, tx| connect_in_terminal(state, &id, tx),
            ));
        }
        if !row.this {
            let count = terminals(state, &id);
            let confirming = count > 0 && page.removing.as_deref() == Some(id.as_str());
            let noun = if count == 1 { "terminal" } else { "terminals" };
            let remove_label = match (confirming, outpost.reach == "reachable") {
                (false, _) => "Remove".to_owned(),
                (true, true) => format!("Remove and close {count} {noun}"),
                (true, false) => format!("Remove and forget {count} {noun}"),
            };
            if outpost.dials_home != Some(true) {
                let id = id.clone();
                actions.push(action(
                    part("repair"),
                    "Re-pair",
                    !online,
                    t,
                    move |state, _| repair(state, &id),
                ));
            }
            {
                let id = id.clone();
                actions.push(action(
                    part("remove"),
                    remove_label,
                    !online,
                    t,
                    move |state, _| remove(state, &id),
                ));
            }
            if confirming {
                let focus = part("remove");
                actions.push(action(
                    part("cancel"),
                    "Cancel",
                    false,
                    t,
                    move |state, tx| {
                        tx.focus(focus.clone(), false);
                        panel(state).removing = None;
                    },
                ));
            }
        }
    }
    let shown = page.details.as_deref() == Some(id.as_str());
    let id = id.clone();
    actions.push(action(
        part("details-toggle"),
        if shown { "Hide details" } else { "Details" },
        false,
        t,
        move |state, _| toggle_details(state, &id),
    ));
    actions
}

/// The machine's health and why, as the home last answered, while machine health is on.
fn health(state: &State, row: &Row, key: &str, t: &Tokens) -> Vec<El> {
    if !crate::machines::enabled(&state.facts) {
        return Vec::new();
    }
    let Some(card) = crate::machines::card_of_row(&state.window.machines, &row.id, row.home) else {
        return Vec::new();
    };
    let reason = card.reason.clone().map(|why| {
        words(
            why.clone(),
            Type::Small,
            crate::machines::ink(&card.health, t),
        )
        .key(format!("{key}.health.reason"))
        .label(why)
        .wrap_anywhere()
        .shrink()
        .min_w(0.0)
    });
    std::iter::once(crate::machines::health_tag(
        format!("{key}.health"),
        card,
        t,
    ))
    .chain(reason)
    .collect()
}

/// A machine's row, and what is under it while it is chosen or a move goes to it.
fn machine_row(
    state: &State,
    row: &Row,
    chosen: bool,
    scale: f32,
    t: &Tokens,
) -> (ListRow, Vec<Block>) {
    let page = &state.window.settings.machines;
    let key = row_key(&row.id);
    let part = |name: &str| format!("{key}.{name}");
    let mut under = Vec::new();
    if row.home {
        under.extend(fix_list(state, &key, t));
    }
    if let Some((blocks, moves)) = move_blocks(state, row, scale, t) {
        under.extend(blocks);
        if !moves.is_empty() {
            under.push(
                moves
                    .into_iter()
                    .fold(Actions::new(part("move.actions")), Actions::push)
                    .build(),
            );
        }
    } else if chosen {
        under.push(
            actions(state, row, t)
                .into_iter()
                .fold(Actions::new(part("actions")), Actions::push)
                .build(),
        );
    }
    if page.details.as_deref() == Some(row.id.as_str()) {
        under.extend(details(state, row, t));
    }
    if let Some(outpost) = row
        .outpost
        .filter(|o| page.removing.as_deref() == Some(o.id.as_str()) && o.reach != "reachable")
    {
        let note = if outpost.dials_home == Some(true) {
            format!(
                "{0} isn't connected. Its daemon and shells keep running there until it next dials this home, then it learns it was removed, stops this home's shells and becomes its own home again. To end that sooner, run this instance's attn enrollment leave on {0}.",
                outpost.name
            )
        } else {
            format!(
                "{} isn't connected. If ssh cannot stop it, its daemon and shells keep running there. Run this instance's attn enrollment leave and attn daemon stop commands there.",
                outpost.name
            )
        };
        under.push(Notice::info(part("remove-note"), note).build(t));
    }
    let row_state = row_state(state, row);
    let tags = Inline::tight()
        .children(
            row.home
                .then(|| El::from(tag(part("home"), "home", Tone::Neutral, t))),
        )
        .child(El::from(tag(part("state"), &row_state, state_tone(&row_state), t)).role("status"))
        .children(health(state, row, &key, t))
        .children(if groups_shown(state) {
            group_tags(&key, groups_of(state, row), t)
        } else {
            Vec::new()
        })
        .children(status_line(state, row).map(|said| {
            words(said.clone(), Type::Small, t.text_tertiary)
                .key(part("status"))
                .label(said)
                .wrap_anywhere()
                .shrink()
                .min_w(0.0)
        }));
    let id = row.id.clone();
    let list_row = ListRow::new(key.clone(), row.name.clone())
        .wrap()
        .title(row.name.clone())
        .subtitle_el(tags)
        .in_view(chosen)
        .on_press_tx(move |state: &mut State, _: &mut Tx| panel(state).chosen = Some(id.clone()));
    (list_row, under)
}

fn add_form(state: &State, t: &Tokens) -> Block {
    let page = &state.window.settings.machines;
    Section::new("settings.machines.add", "Add a machine")
        .form()
        .push(
            Field::new("settings.machines.name", "Name")
                .control(line_box(
                    TextInput::new(&page.name)
                        .key("settings.machines.name")
                        .label("Name")
                        .placeholder("Optional")
                        .on_edit(|state: &mut State| &mut panel(state).name)
                        .on_submit(add),
                    FieldState::Ready,
                    t,
                ))
                .build(t),
        )
        .push(
            Field::new("settings.machines.destination", "ssh destination")
                .control(line_box(
                    TextInput::new(&page.destination)
                        .key("settings.machines.destination")
                        .label("ssh destination")
                        .placeholder("user@host")
                        .on_edit(|state: &mut State| &mut panel(state).destination)
                        .on_submit(add),
                    FieldState::Ready,
                    t,
                ))
                .build(t),
        )
        .push(
            Actions::new("settings.machines.add.actions")
                .push(
                    Button::new("Add")
                        .look(Look::Primary)
                        .disabled(!can_add(state))
                        .on_press_tx(add)
                        .build(t)
                        .key("settings.machines.submit"),
                )
                .build(),
        )
        .build(t)
}

pub(super) fn page(state: &State, scale: f32, t: &Tokens) -> Vec<Block> {
    let page = &state.window.settings.machines;
    let mut shown = Vec::new();
    if let Some(error) = page.terminal_error.as_ref().or(page.command_error.as_ref()) {
        shown.push(Notice::error("settings.machines.error", error.clone()).build(t));
    }
    if !connected(state) {
        shown.push(Notice::info("settings.machines.offline", NOT_CONNECTED).build(t));
    }
    let chosen = chosen(state);
    let chooser = chosen.as_deref().map(row_key);
    let rows = rows(state);
    let list = rows
        .iter()
        .map(|row| {
            machine_row(
                state,
                row,
                chosen.as_deref() == Some(row.id.as_str()),
                scale,
                t,
            )
        })
        .fold(
            List::new(LIST, "Machines")
                .chooser(chooser)
                .on_key(list_key),
            |list, (row, under)| list.row_with(row, under),
        )
        .build(t);
    shown.push(
        Section::new("settings.block.machines.list", "Machines")
            .push(list)
            .build(t),
    );
    shown.push(add_form(state, t));
    shown
}
