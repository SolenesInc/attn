pub(crate) mod agents;
mod memory;
mod names;
pub(crate) mod paths;
pub(crate) mod pull_request;
mod view;

use attn_protocol::{
    LaunchWorktree, ProfileID, RecentLocation, SessionPlacement, SetSettingMessage,
    SpawnResultMessage, SpawnSessionMessage,
};
use rune::{Chord, KeyEvent, LiveRegion, Tx};

use crate::State;
use crate::launcher::Launcher;
use crate::launcher::note;
use crate::launcher::other::Aim;
use crate::module::offered;
pub(crate) use agents::{Agents, LAUNCHER_LISTS, Lists, Runs, TERMINAL};
pub(crate) use memory::{Memory, remember, remembered};
pub(crate) use paths::display as display_path;
pub(crate) use view::{desktop_label, dialog, inline, rail};

pub(crate) const SAVED_AGENT: &str = "new_session_agent";
const SAVED_YOLO: &str = "new_session_yolo_local";
pub(crate) const NO_DESKTOP: &str =
    "No desktop is open yet; choose a profile before starting an agent.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Direction {
    #[default]
    Vertical,
    Horizontal,
}

impl Direction {
    fn wire(self) -> &'static str {
        match self {
            Direction::Vertical => "vertical",
            Direction::Horizontal => "horizontal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    Dialog,
    Inline,
}

impl Which {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Which::Dialog => "new-session",
            Which::Inline => "launcher",
        }
    }
}

pub(crate) struct Offer {
    pub(crate) agents: Agents,
    pub(crate) missing: Option<(String, std::collections::BTreeSet<String>)>,
    pub(crate) outpost: bool,
}

pub(crate) struct Choice {
    runs: Option<Runs>,
    changes: Option<Runs>,
    cli: String,
    chat: Option<String>,
    terminal: bool,
    pub(crate) yolo: bool,
    pub(crate) asked: bool,
}

impl Choice {
    pub(crate) fn new(settings: &std::collections::BTreeMap<String, String>) -> Choice {
        Choice {
            runs: None,
            changes: None,
            cli: settings.get(SAVED_AGENT).cloned().unwrap_or_default(),
            chat: None,
            terminal: false,
            yolo: agents::saved_yolo(settings),
            asked: false,
        }
    }

    pub(crate) fn pick(&mut self, runs: Runs, agent: &str) {
        self.asked = false;
        self.terminal = agent == TERMINAL;
        if self.terminal {
            return;
        }
        self.runs = Some(runs);
        match runs {
            Runs::Cli => self.cli = agent.to_owned(),
            Runs::Chat => self.chat = Some(agent.to_owned()),
        }
    }

    /// Opens on what a failed launch started, which stays on offer whatever the setting shows.
    pub(crate) fn change_of(&mut self, runs: Runs, agent: &str) {
        self.changes = Some(runs);
        self.pick(runs, agent);
    }

    fn switch_to(&mut self, runs: Runs) {
        self.asked = false;
        self.terminal = false;
        self.runs = Some(runs);
    }

    /// What the launcher starts: what the setting shows, and what a failed launch being changed
    /// was, whatever the setting shows.
    pub(crate) fn shown(&self, state: &State) -> Vec<Runs> {
        let mut shown = Lists::shown(state);
        shown.extend(
            self.changes
                .filter(|runs| !shown.contains(runs) && runs.offered(state)),
        );
        shown
    }

    pub(crate) fn runs(&self, state: &State) -> Runs {
        let shown = self.shown(state);
        (self.runs.filter(|runs| shown.contains(runs))).unwrap_or(shown[0])
    }

    pub(crate) fn agent(&self, state: &State) -> String {
        let agents = Agents::from_catalog(&state.facts.harnesses, self.runs(state));
        self.agent_among(state, &agents)
    }

    pub(crate) fn agent_among(&self, state: &State, agents: &Agents) -> String {
        if self.terminal {
            return TERMINAL.to_owned();
        }
        match (agents.runs, &self.chat) {
            (Runs::Cli, _) => agents.resolve(&self.cli),
            (Runs::Chat, Some(picked)) => agents.resolve(picked),
            (Runs::Chat, None) => agents.resolve(&agents::new_chat_harness(&state.facts.settings)),
        }
    }

    /// Whether `agent` runs without asking, or `None` where it leaves no choice.
    pub(crate) fn yolo_for(&self, state: &State, agent: &str) -> Option<bool> {
        agents::takes_yolo(state, self.runs(state), agent).then_some(self.yolo)
    }
}

#[derive(Default)]
pub struct Launching {
    pub(crate) dialog: Option<Box<Launcher>>,
    pub(crate) inline: Option<Box<Launcher>>,
    pub(crate) starting: Option<Starting>,
    shown_on: Option<String>,
    pub(crate) home: String,
    pub(crate) recents: Vec<RecentLocation>,
    replacing: std::collections::BTreeMap<String, String>,
    openings: u64,
    pub(crate) note_folder: Option<String>,
}

impl Launching {
    fn kept(&self) -> (Option<u64>, Option<String>, Option<String>) {
        (
            self.inline.as_ref().map(|l| l.opening),
            self.starting.as_ref().map(|s| s.desktop.clone()),
            self.shown_on.clone(),
        )
    }

    pub(crate) fn shown_inline(&self) -> Option<&Launcher> {
        self.inline
            .as_deref()
            .filter(|l| l.desktop.is_some() && l.desktop == self.shown_on)
    }

    pub(crate) fn shown_starting(&self) -> Option<&Starting> {
        self.starting
            .as_ref()
            .filter(|s| self.shown_on.as_deref() == Some(s.desktop.as_str()))
    }

    pub(crate) fn openings(&self) -> u64 {
        self.openings
    }

    pub(crate) fn launcher(&self, which: Which) -> Option<&Launcher> {
        match which {
            Which::Dialog => self.dialog.as_deref(),
            Which::Inline => self.inline.as_deref(),
        }
    }

    pub(crate) fn launcher_mut(&mut self, which: Which) -> Option<&mut Launcher> {
        match which {
            Which::Dialog => self.dialog.as_deref_mut(),
            Which::Inline => self.inline.as_deref_mut(),
        }
    }
}

pub(crate) struct Starting {
    pub(crate) desktop: String,
}

pub(crate) fn worktree_name(taken: &[String]) -> String {
    names::worktree_name(taken, &mut names::SystemDraw)
}

pub(crate) fn new_session(
    state: &mut State,
    direction: Direction,
    agent: Option<&str>,
    tx: &mut Tx,
) {
    if agent.is_none()
        && let Some(launcher) = state.window.launching.shown_inline()
    {
        let key = launcher.field_key();
        if state.window.layer().is_none() {
            tx.focus_and_reveal(key, false);
        }
        return;
    }
    open_dialog(state, direction, agent, tx);
}

/// Opens the launcher on the notes of this profile.
pub(crate) fn notes(state: &mut State, aim: Aim, tx: &mut Tx) {
    let which = launcher_in_front(state, tx);
    note::enter(state, which, aim, tx);
}

fn launcher_in_front(state: &mut State, tx: &mut Tx) -> Which {
    match state.window.launching.shown_inline() {
        Some(launcher) if state.window.layer().is_none() => {
            tx.focus_and_reveal(launcher.field_key(), false);
            Which::Inline
        }
        _ => {
            open_dialog(state, Direction::Vertical, None, tx);
            Which::Dialog
        }
    }
}

pub(crate) fn new_session_at(state: &mut State, path: &str, tx: &mut Tx) {
    open_dialog(state, Direction::Vertical, None, tx);
    crate::launcher::set_query(state, Which::Dialog, path.to_owned(), tx);
}

fn open_dialog(state: &mut State, direction: Direction, agent: Option<&str>, tx: &mut Tx) {
    let launcher = Launcher::open(Which::Dialog, None, None, direction, agent, state);
    show_launcher(state, launcher, tx);
}

pub(crate) fn show_launcher(state: &mut State, launcher: Launcher, tx: &mut Tx) {
    let key = launcher.field_key();
    let stacked = launcher.choosing.is_some();
    state.window.launching.openings = launcher.opening;
    state.window.launching.dialog = Some(Box::new(launcher));
    if stacked {
        state.window.push_layer(
            crate::shell::Layer::NewSession,
            crate::focus::FocusReturn::control_or_modal(tx),
        );
    } else {
        state.window.open_layer(crate::shell::Layer::NewSession);
    }
    tx.focus_and_reveal(key, false);
    opened(state, Which::Dialog, tx);
}

fn opened(state: &mut State, which: Which, tx: &mut Tx) {
    show_chosen(state, which, tx);
    crate::launcher::opened(state, which, tx);
}

pub(crate) fn reconnected(state: &mut State, tx: &mut Tx) {
    for which in [Which::Dialog, Which::Inline] {
        if state.window.launching.launcher(which).is_some() {
            opened(state, which, tx);
        }
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    close_with(state, None, tx);
}

pub(crate) fn close_with(state: &mut State, folder: Option<String>, tx: &mut Tx) {
    let chooser = state
        .window
        .launching
        .dialog
        .take()
        .and_then(|mut launcher| launcher.choosing.take());
    crate::focus::close_layer(state, crate::shell::Layer::NewSession, tx);
    if let Some(chooser) = chooser {
        crate::folders::answered(state, chooser.purpose, folder, tx);
    }
}

pub(crate) fn rests_on_inline(state: &State, focused: &str) -> bool {
    state
        .window
        .launching
        .shown_inline()
        .is_some_and(|launcher| launcher.field_key() == focused)
}

pub(crate) fn agent_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !ev.mods.alt || ev.mods.cmd || ev.mods.ctrl {
        return false;
    }
    let platform = attn_ui::platform();
    let pressed = |spec: &str| {
        Chord::parse(spec)
            .expect("a picker chord parses")
            .matches_tx_on(ev, tx, platform)
    };
    let Some(agents) = state
        .window
        .launching
        .launcher(which)
        .map(|l| l.agents(state))
    else {
        return false;
    };
    if pressed("alt+q") {
        let makes_another =
            (state.window.launching.launcher(which)).is_some_and(|l| l.other.is_some());
        if !makes_another {
            toggle_yolo(state, which);
            say_yolo(state, which, tx);
        }
        return true;
    }
    if pressed("alt+c") {
        if toggle_runs(state, which) {
            say_runs(state, which, tx);
        }
        return true;
    }
    if pressed("alt+t") {
        choose_agent(state, which, TERMINAL);
        say_agent(state, which, tx);
        return true;
    }
    if pressed("alt+n") {
        note::enter(state, which, Aim::New, tx);
        tx.announce("Note", LiveRegion::Polite);
        return true;
    }
    if pressed("alt+b") && offers_board(state) {
        make_board(state, which, tx);
        return true;
    }
    if pressed("alt+p") && offers_browser(state) {
        open_browser(state, which, tx);
        return true;
    }
    let listed = agents.listed(state.facts.harnesses_loaded);
    for (n, agent) in listed.iter().enumerate().take(9) {
        if pressed(&format!("alt+{}", n + 1)) {
            if agents.selectable(agent) {
                choose_agent(state, which, agent);
                say_agent(state, which, tx);
            }
            return true;
        }
    }
    (1..=9).any(|n| pressed(&format!("alt+{n}")))
}

/// The command of the built-in Board that makes a board.
const NEW_BOARD: (&str, &str) = ("draw", "new");

pub(crate) fn offers_board(state: &State) -> bool {
    let (module, command) = NEW_BOARD;
    offered::offer(&state.facts, module, command).is_some()
}

/// Leaves the launcher for the palette, where the Board asks what to call the new board.
pub(crate) fn make_board(state: &mut State, which: Which, tx: &mut Tx) {
    if which == Which::Dialog {
        close(state, tx);
    }
    let (module, command) = NEW_BOARD;
    let profile = state.facts.profiles.selected.clone();
    offered::run(state, &profile, module, command, tx);
}

pub(crate) fn offers_browser(state: &State) -> bool {
    crate::browser::hosts_pages() && state.facts.current_desktop().is_some()
}

/// Leaves the launcher for the desktop's browser tile, with its address field ready.
pub(crate) fn open_browser(state: &mut State, which: Which, tx: &mut Tx) {
    if which == Which::Dialog {
        close(state, tx);
    }
    crate::browser::open_for_address(state, tx);
}

pub(crate) fn show_chosen(state: &State, which: Which, tx: &mut Tx) {
    if let Some(picker) = state.window.launching.launcher(which) {
        tx.scroll_into_view_in(
            format!("{}.agents", which.key()),
            view::chosen_key(state, picker),
        );
    }
}

fn say_agent(state: &State, which: Which, tx: &mut Tx) {
    show_chosen(state, which, tx);
    if let Some(picker) = state.window.launching.launcher(which) {
        let agent = picker.agent(state);
        tx.announce(
            agents::named(&state.facts.harnesses, &agent),
            LiveRegion::Polite,
        );
    }
}

fn say_runs(state: &State, which: Which, tx: &mut Tx) {
    show_chosen(state, which, tx);
    let Some(picker) = state.window.launching.launcher(which) else {
        return;
    };
    let runs = picker.choice.runs(state).name();
    let agent = picker.agent(state);
    let words = if agent.is_empty() {
        runs.to_owned()
    } else {
        format!("{runs}, {}", agents::named(&state.facts.harnesses, &agent))
    };
    tx.announce(words, LiveRegion::Polite);
}

fn say_yolo(state: &State, which: Which, tx: &mut Tx) {
    let Some(picker) = state.window.launching.launcher(which) else {
        return;
    };
    let yolo = view::yolo(state, picker);
    let words = match (yolo.locked, yolo.on) {
        (Some(why), _) => why,
        (None, true) => "YOLO on".to_owned(),
        (None, false) => "YOLO off".to_owned(),
    };
    tx.announce(words, LiveRegion::Polite);
}

pub(crate) fn choose_agent(state: &mut State, which: Which, agent: &str) {
    let Some(launcher) = state.window.launching.launcher(which) else {
        return;
    };
    let agents = launcher.agents(state);
    if agent != TERMINAL && !agents.selectable(agent) {
        return;
    }
    let Some(picker) = state.window.launching.launcher_mut(which) else {
        return;
    };
    picker.other = None;
    picker.choice.pick(agents.runs, agent);
    if agent != TERMINAL && agents.runs == Runs::Cli {
        set_setting(state, SAVED_AGENT, agent);
    }
}

pub(crate) fn switch_to(state: &mut State, which: Which, runs: Runs) {
    if let Some(picker) = state.window.launching.launcher_mut(which) {
        picker.other = None;
        picker.choice.switch_to(runs);
    }
}

fn toggle_runs(state: &mut State, which: Which) -> bool {
    let Some(picker) = state.window.launching.launcher(which) else {
        return false;
    };
    let now = picker.choice.runs(state);
    let other = (picker.choice.shown(state).into_iter()).find(|runs| *runs != now);
    if let Some(other) = other {
        switch_to(state, which, other);
    }
    other.is_some()
}

pub(crate) fn toggle_yolo(state: &mut State, which: Which) {
    let takes = (state.window.launching.launcher(which))
        .is_some_and(|p| p.choice.yolo_for(state, &p.agent(state)).is_some());
    let Some(choice) = (state.window.launching.launcher_mut(which))
        .filter(|_| takes)
        .map(|l| &mut l.choice)
    else {
        return;
    };
    choice.yolo = !choice.yolo;
    let value = if choice.yolo { "true" } else { "false" };
    set_setting(state, SAVED_YOLO, value);
}

pub(crate) fn set_setting(state: &State, key: &str, value: &str) {
    let _ = state.daemon.send(&SetSettingMessage {
        key: key.into(),
        value: value.into(),
        ..SetSettingMessage::new()
    });
}

struct Target {
    desktop: String,
    anchor: Option<String>,
    spawned_from: Option<attn_protocol::SessionID>,
}

fn target(state: &State, desktop: Option<&str>, anchor: Option<&str>) -> Option<Target> {
    let facts = &state.facts;
    let desktop = match desktop {
        Some(id) => facts.desktops.iter().find(|d| d.id == id),
        None => facts.current_desktop(),
    }?;
    let anchor = anchor
        .filter(|a| desktop.panes.iter().any(|p| p.pane_id == *a))
        .map(str::to_owned)
        .or_else(|| Some(state.window.desk.acting_leaf(desktop)).filter(|leaf| !leaf.is_empty()));
    let spawned_from = anchor
        .as_ref()
        .and_then(|a| desktop.panes.iter().find(|p| p.pane_id == *a))
        .filter(|p| !p.session_id.is_empty())
        .map(|p| attn_protocol::SessionID::new(&p.session_id));
    Some(Target {
        desktop: desktop.id.clone(),
        anchor,
        spawned_from,
    })
}

pub(crate) fn leave_for_tile(state: &mut State, which: Which, tx: &mut Tx) {
    match which {
        Which::Dialog => close(state, tx),
        Which::Inline => {
            let launching = &mut state.window.launching;
            let desktop = launching.inline.take().and_then(|l| l.desktop.clone());
            launching.starting = desktop.map(|desktop| Starting { desktop });
        }
    }
}

pub(crate) struct Spawn {
    pub(crate) path: String,
    pub(crate) agent: String,
    pub(crate) kind: Option<&'static str>,
    pub(crate) yolo: Option<bool>,
    pub(crate) desktop: Option<String>,
    pub(crate) anchor: Option<String>,
    pub(crate) direction: Direction,
    pub(crate) label: Option<String>,
    pub(crate) host: Option<String>,
    pub(crate) worktree: Option<LaunchWorktree>,
    pub(crate) repository: Option<String>,
    pub(crate) command: Option<String>,
}

pub(crate) fn spawn(state: &mut State, spawn: Spawn, tx: &mut Tx) {
    spawn_then(
        state,
        spawn,
        |state, id, result, tx| {
            if let Err(error) = result
                && !placed(state, id)
            {
                state.window.notify(error, tx);
            }
        },
        tx,
    );
}

pub(crate) fn spawn_then(
    state: &mut State,
    spawn: Spawn,
    then: impl FnOnce(&mut State, &str, Result<(), String>, &mut Tx) + 'static,
    tx: &mut Tx,
) -> Option<String> {
    let id = session_id();
    let Some(target) = target(state, spawn.desktop.as_deref(), spawn.anchor.as_deref()) else {
        state.window.launching.starting = None;
        then(state, &id, Err(NO_DESKTOP.into()), tx);
        return None;
    };
    let session = id.clone();
    let started = crate::desktop::arrival::Shown::Session(id.clone());
    crate::desktop::arrival::expect_started(state, id.clone(), tx);
    let kind = (spawn.kind.map(attn_protocol::SessionKind::from_wire)).or_else(|| {
        crate::harness::catalog::launch_kind(&state.facts.harnesses, &spawn.agent)
            .map(attn_protocol::SessionKind::from_wire)
    });
    let agent = agents::launched_as(state, spawn.kind, &spawn.agent);
    let message = SpawnSessionMessage {
        id: attn_protocol::SessionID::new(&id),
        cwd: spawn.path,
        agent,
        kind,
        placement: Some(SessionPlacement {
            desktop_id: Some(target.desktop.clone()),
            direction: Some(attn_protocol::LayoutSplitDirection::from_wire(
                spawn.direction.wire(),
            )),
            anchor_pane_id: target.anchor,
            ask_id: None,
            ask_command: None,
            move_check: None,
            chat_sign_in: None,
        }),
        cols: 80,
        rows: 24,
        label: spawn.label,
        yolo_mode: spawn.yolo,
        spawned_from: target.spawned_from,
        host: spawn.host,
        worktree: spawn.worktree,
        repository: spawn.repository,
        command: spawn.command,
        profile_id: ProfileID::new(&state.facts.profiles.selected),
        ..SpawnSessionMessage::new()
    };
    let asked = id.clone();
    let sent = state.ask_as(
        id.clone(),
        &message,
        move |state, reply, tx| {
            state.window.launching.starting = None;
            let result: Option<SpawnResultMessage> = reply.parse();
            let outcome = match result {
                Some(SpawnResultMessage {
                    success: true,
                    pane_id: Some(_),
                    ..
                }) => Ok(()),
                Some(SpawnResultMessage { success: true, .. }) => {
                    crate::desktop::arrival::forget(state, &started);
                    Ok(())
                }
                _ if crate::launch_tile::launch_of(&state.facts, &session).is_some() => {
                    crate::desktop::arrival::forget(state, &started);
                    Ok(())
                }
                other => {
                    crate::desktop::arrival::forget(state, &started);
                    Err(other
                        .and_then(|r| r.error)
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Failed to start the agent".into()))
                }
            };
            settle_replacement(state, &asked, outcome.is_ok(), tx);
            then(state, &asked, outcome, tx);
            let _ = follow(state, tx);
        },
        tx,
    );
    sent.then_some(id)
}

pub(crate) fn placed(state: &State, session: &str) -> bool {
    state
        .facts
        .desktops
        .iter()
        .any(|d| d.panes.iter().any(|p| p.session_id == session))
}

pub(crate) fn replace(state: &mut State, by: String, failed: String) {
    state.window.launching.replacing.insert(by, failed);
}

fn close_replaced(state: &mut State, tx: &mut Tx) {
    let ready: Vec<String> = state
        .window
        .launching
        .replacing
        .keys()
        .filter(|by| placed(state, by))
        .cloned()
        .collect();
    for by in ready {
        settle_replacement(state, &by, true, tx);
    }
}

fn settle_replacement(state: &mut State, by: &str, placed: bool, tx: &mut Tx) {
    let Some(failed) = state.window.launching.replacing.remove(by) else {
        return;
    };
    if placed {
        crate::launch_tile::close(state, &failed, tx);
    }
}

fn session_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    let (a, b) = (random(), random());
    let b = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    let a = (a & 0xffff_ffff_ffff_0fff) | 0x0000_0000_0000_4000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xffff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    close_replaced(state, tx);
    let facts = &state.facts;
    let empty = |id: &str| {
        facts
            .desktops
            .iter()
            .any(|d| d.id == id && crate::desktop::holds_nothing(d))
    };
    let shown = facts
        .current_desktop()
        .filter(|d| {
            crate::desktop::holds_nothing(d) && state.window.view == crate::shell::View::Desktop
        })
        .map(|d| d.id.clone());
    let launching = &mut state.window.launching;
    let before = launching.kept();
    if launching
        .inline
        .as_ref()
        .is_some_and(|l| !l.desktop.as_deref().is_some_and(empty))
    {
        launching.inline = None;
    }
    if launching
        .starting
        .as_ref()
        .is_some_and(|s| !empty(&s.desktop))
    {
        launching.starting = None;
    }
    let arrived = shown.is_some() && shown != launching.shown_on;
    launching.shown_on = shown.clone();
    if let Some(desktop) = shown {
        if launching.shown_inline().is_none() && launching.shown_starting().is_none() {
            let launcher = Launcher::open(
                Which::Inline,
                Some(desktop),
                None,
                Direction::Vertical,
                None,
                state,
            );
            state.window.launching.openings = launcher.opening;
            state.window.launching.inline = Some(Box::new(launcher));
            opened(state, Which::Inline, tx);
            state.window.focus_inline_if_empty(tx);
        } else if arrived {
            state.window.focus_inline_if_empty(tx);
        }
    }
    state.window.launching.kept() != before
}

pub(crate) fn ask_for_harness(state: &mut State, which: Which, tx: &mut Tx) {
    if let Some(picker) = state.window.launching.launcher_mut(which) {
        picker.choice.asked = true;
    }
    tx.announce(agents::choose_one(), LiveRegion::Polite);
}
