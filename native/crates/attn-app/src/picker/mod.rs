pub(crate) mod agents;
mod memory;
mod names;
pub(crate) mod paths;
pub(crate) mod pull_request;
mod view;

use attn_protocol::{
    LaunchWorktree, RecentLocation, SessionPlacement, SetSettingMessage, SpawnResultMessage,
    SpawnSessionMessage,
};
use rune::{Chord, KeyEvent, KeyPlatform, LiveRegion, Tx};

use crate::State;
use crate::launcher::Launcher;
pub(crate) use agents::{Agents, CHAT, TERMINAL};
pub(crate) use memory::{Memory, remember, remembered};
pub(crate) use paths::display as display_path;
pub(crate) use view::{
    AgentOption, agent_options, desktop_label, dialog, harness_toggle, inline, yolo, yolo_control,
};

pub(crate) const SAVED_AGENT: &str = "new_session_agent";
const SAVED_YOLO: &str = "new_session_yolo_local";
const PROJECTS: &str = "projects_directory";
pub(crate) const NO_DESKTOP: &str =
    "No desktop is open yet; choose a profile before starting an agent.";

/// Where a new pane goes beside the one it starts from.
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

/// The picker over the app (⌘N) or the one an empty desktop shows in place of tiles.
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

/// The harnesses a launcher offers for the machine it would start on.
pub(crate) struct Offer {
    pub(crate) agents: Agents,
    /// The name of the machine a start would go to, and the harnesses it lacks.
    pub(crate) missing: Option<(String, std::collections::BTreeSet<String>)>,
    /// A start would go to an outpost, so this machine's checks do not apply.
    pub(crate) outpost: bool,
}

/// The harness a launcher starts and whether it starts it in YOLO mode, as the user left them.
pub(crate) struct Choice {
    /// The agent the user picked, or the saved one; [`Choice::agent`] is what launches.
    wanted: String,
    pub(crate) yolo: bool,
    /// A start found no harness chosen, so the toggle asks for one.
    pub(crate) asked: bool,
}

impl Choice {
    pub(crate) fn new(
        agent: Option<&str>,
        settings: &std::collections::BTreeMap<String, String>,
    ) -> Choice {
        let preferred = agent
            .or(settings.get(SAVED_AGENT).map(String::as_str))
            .unwrap_or_default();
        Choice {
            wanted: preferred.to_owned(),
            yolo: agents::saved_yolo(settings),
            asked: false,
        }
    }

    /// The agent a launch starts: the wanted one while this machine has it, else none.
    pub(crate) fn agent(&self, state: &State) -> String {
        self.agent_among(&Agents::from_catalog(&state.facts.harnesses))
    }

    /// The agent a launch starts among the harnesses `agents` offers.
    pub(crate) fn agent_among(&self, agents: &Agents) -> String {
        agents.resolve(&self.wanted)
    }

    /// Whether a launch of `agent` starts in YOLO mode: chosen, and the agent supports it.
    pub(crate) fn yolo_for(&self, state: &State, agent: &str) -> bool {
        self.yolo
            && crate::harness::catalog::options(&state.facts.harnesses, agent)
                .is_some_and(|o| o.yolo)
    }
}

/// What the new-session launchers share, and remember between openings.
#[derive(Default)]
pub struct Launching {
    pub(crate) dialog: Option<Box<Launcher>>,
    /// The launcher of an empty desktop, kept while that desktop stays empty so a pick the
    /// user left behind still starts there.
    pub(crate) inline: Option<Box<Launcher>>,
    pub(crate) starting: Option<Starting>,
    /// The empty desktop on screen, whose launcher shows.
    shown_on: Option<String>,
    pub(crate) home: String,
    pub(crate) recents: Vec<RecentLocation>,
    /// Failed launches a start from Change… closes once its session is placed, by that session.
    replacing: std::collections::BTreeMap<String, String>,
    openings: u64,
    /// The folder the Note kind last wrote in, as Tab left it.
    pub(crate) note_folder: Option<String>,
}

impl Launching {
    /// Which launchers are kept, and where: what `follow` changes.
    fn kept(&self) -> (Option<u64>, Option<String>, Option<String>) {
        (
            self.inline.as_ref().map(|l| l.opening),
            self.starting.as_ref().map(|s| s.desktop.clone()),
            self.shown_on.clone(),
        )
    }

    /// The launcher on screen: the one of the empty desktop shown.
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

/// An empty desktop's start, until its tile arrives.
pub(crate) struct Starting {
    pub(crate) desktop: String,
}

/// A fresh name for a new worktree, one none of `taken` has.
pub(crate) fn worktree_name(taken: &[String]) -> String {
    names::worktree_name(taken, &mut names::SystemDraw)
}

/// ⌘N, ⌘⇧N, ⌘T and New agent: the empty desktop's launcher takes it when one shows and no
/// harness was named, else the dialog opens.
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
        if state.window.layer.is_none() {
            tx.focus(key, false);
        }
        return;
    }
    open_dialog(state, direction, agent, tx);
}

/// The new-note key, and ⌘N inside the Notebook: the launcher on the Note kind, the empty
/// desktop's when one shows, else the dialog.
pub(crate) fn new_note(state: &mut State, tx: &mut Tx) {
    let which = match state.window.launching.shown_inline() {
        Some(launcher) if state.window.layer.is_none() => {
            tx.focus(launcher.field_key(), false);
            Which::Inline
        }
        _ => {
            open_dialog(state, Direction::Vertical, None, tx);
            Which::Dialog
        }
    };
    crate::launcher::note::enter(state, which, tx);
}

/// Opens the new agent dialog with `path` in its field, for the user to choose the harness.
pub(crate) fn new_session_at(state: &mut State, path: &str, tx: &mut Tx) {
    open_dialog(state, Direction::Vertical, None, tx);
    crate::launcher::set_query(state, Which::Dialog, path.to_owned(), tx);
}

fn open_dialog(state: &mut State, direction: Direction, agent: Option<&str>, tx: &mut Tx) {
    let launcher = Launcher::open(Which::Dialog, None, None, direction, agent, state);
    show_launcher(state, launcher, tx);
}

/// Shows `launcher` as the dialog, as ⌘N shows a new one.
pub(crate) fn show_launcher(state: &mut State, launcher: Launcher, tx: &mut Tx) {
    let key = launcher.field_key();
    state.window.launching.openings = launcher.opening;
    state.window.launching.dialog = Some(Box::new(launcher));
    state.window.layer = Some(crate::shell::Layer::NewSession);
    tx.focus(key, false);
    opened(state, Which::Dialog, tx);
}

/// Asks what a newly opened launcher shows.
fn opened(state: &mut State, which: Which, tx: &mut Tx) {
    show_agent(state, which, tx);
    crate::launcher::opened(state, which, tx);
}

/// Asks again what the open pickers show, after the connection that would have answered them
/// ended.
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

/// Closes the dialog. A folder chooser gives back what it covered and answers what asked it
/// with `folder`.
pub(crate) fn close_with(state: &mut State, folder: Option<String>, tx: &mut Tx) {
    let chooser = state
        .window
        .launching
        .dialog
        .take()
        .and_then(|mut launcher| launcher.choosing.take());
    let (layer, focus) = chooser.as_ref().map(|c| c.back.clone()).unwrap_or_default();
    if state.window.layer == Some(crate::shell::Layer::NewSession) {
        state.window.layer = layer;
    }
    match focus {
        Some(key) => tx.focus(key, false),
        None => refocus_inline(state, tx),
    }
    if let Some(chooser) = chooser {
        crate::folders::answered(state, chooser.purpose, folder, tx);
    }
}

/// Gives the empty desktop's launcher the keyboard back once nothing covers it and no open
/// drawer has it.
pub(crate) fn refocus_inline(state: &State, tx: &mut Tx) {
    refocus_inline_window(&state.window, tx);
}

/// Whether `focused` is where the empty desktop's launcher puts the keyboard on its own.
pub(crate) fn rests_on_inline(state: &State, focused: &str) -> bool {
    state
        .window
        .launching
        .shown_inline()
        .is_some_and(|launcher| launcher.field_key() == focused)
}

pub(crate) fn refocus_inline_window(window: &crate::shell::Window, tx: &mut Tx) {
    if window.layer.is_none()
        && !window.drawer_has_keyboard(tx)
        && let Some(launcher) = window.launching.shown_inline()
    {
        tx.focus(launcher.field_key(), false);
    }
}

/// ⌥T, ⌥Q and ⌥1 to ⌥9, by key position, wherever the keyboard is in the picker.
pub(crate) fn agent_key(state: &mut State, which: Which, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !ev.mods.alt || ev.mods.cmd || ev.mods.ctrl {
        return false;
    }
    let platform = KeyPlatform::current();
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
        toggle_yolo(state, which);
        say_yolo(state, which, tx);
        return true;
    }
    if pressed("alt+t") {
        choose_agent(state, which, TERMINAL);
        say_agent(state, which, tx);
        return true;
    }
    if pressed("alt+n") {
        crate::launcher::note::enter(state, which, tx);
        tx.announce("Note", LiveRegion::Polite);
        return true;
    }
    let numbered = numbered(&agents, state.facts.harnesses_loaded);
    for (n, agent) in numbered.iter().enumerate().take(9) {
        if pressed(&format!("alt+{}", n + 1)) {
            if agents.selectable(agent) {
                let agent = agent.clone();
                choose_agent(state, which, &agent);
                say_agent(state, which, tx);
            }
            return true;
        }
    }
    (1..=9).any(|n| pressed(&format!("alt+{n}")))
}

/// Show the chosen harness in the controls' band, which scrolls where the window is short.
fn show_agent(state: &State, which: Which, tx: &mut Tx) {
    if let Some(picker) = state.window.launching.launcher(which) {
        let w = which.key();
        tx.scroll_into_view_in(
            format!("{w}.controls"),
            format!("{w}.agent.{}", picker.agent(state)),
        );
    }
}

/// Show the harness a key chose and tell a screen reader, since the keyboard stays in the path
/// field.
fn say_agent(state: &State, which: Which, tx: &mut Tx) {
    show_agent(state, which, tx);
    if let Some(picker) = state.window.launching.launcher(which) {
        let agent = picker.agent(state);
        tx.announce(
            agents::named(&state.facts.harnesses, &agent),
            LiveRegion::Polite,
        );
    }
}

/// Tell a screen reader what ⌥Q left the YOLO switch at, since the keyboard stays in the path
/// field.
fn say_yolo(state: &State, which: Which, tx: &mut Tx) {
    let Some(picker) = state.window.launching.launcher(which) else {
        return;
    };
    let agent = picker.agent(state);
    let words = if !crate::harness::catalog::options(&state.facts.harnesses, &agent)
        .is_some_and(|o| o.yolo)
    {
        agents::no_yolo(&state.facts.harnesses, &agent)
    } else if picker.choice.yolo {
        "YOLO on".to_owned()
    } else {
        "YOLO off".to_owned()
    };
    tx.announce(words, LiveRegion::Polite);
}

/// The agents ⌥1 to ⌥9 pick, in list order, once the catalog arrives.
pub(crate) fn numbered(agents: &Agents, loaded: bool) -> Vec<String> {
    if !loaded {
        return Vec::new();
    }
    agents
        .listed(true)
        .into_iter()
        .filter(|a| a != TERMINAL)
        .collect()
}

/// The harness toggle's segment for the Note kind.
pub(crate) const NOTE: &str = "note";

/// A press on a segment of the harness toggle: a harness, or the Note kind.
pub(crate) fn pick_segment(state: &mut State, which: Which, segment: &str, tx: &mut Tx) {
    match segment {
        NOTE => crate::launcher::note::enter(state, which, tx),
        agent => choose_agent(state, which, agent),
    }
}

pub(crate) fn choose_agent(state: &mut State, which: Which, agent: &str) {
    let Some(agents) = state
        .window
        .launching
        .launcher(which)
        .map(|l| l.agents(state))
    else {
        return;
    };
    if !agents.selectable(agent) {
        return;
    }
    let Some(picker) = state.window.launching.launcher_mut(which) else {
        return;
    };
    picker.note = None;
    picker.choice.wanted = agent.to_owned();
    picker.choice.asked = false;
    if !Agents::everywhere(agent) {
        set_setting(state, SAVED_AGENT, agent);
    }
}

pub(crate) fn toggle_yolo(state: &mut State, which: Which) {
    let supported = state.window.launching.launcher(which).is_some_and(|p| {
        crate::harness::catalog::options(&state.facts.harnesses, &p.agent(state))
            .is_some_and(|o| o.yolo)
    });
    let Some(choice) = state
        .window
        .launching
        .launcher_mut(which)
        .filter(|_| supported)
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

/// Where a pick lands: its desktop, the pane it goes beside, the session it was started from.
struct Target {
    desktop: String,
    anchor: Option<String>,
    spawned_from: Option<String>,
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
        .map(|p| p.session_id.clone());
    Some(Target {
        desktop: desktop.id.clone(),
        anchor,
        spawned_from,
    })
}

/// A launcher whose start shows on its tile: the dialog closes; the inline launcher's desktop
/// stays blank until the tile arrives.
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
    pub(crate) yolo: bool,
    pub(crate) desktop: Option<String>,
    pub(crate) anchor: Option<String>,
    pub(crate) direction: Direction,
    /// The name the caller chose for the session; the daemon names a session given none.
    pub(crate) label: Option<String>,
    /// The outpost the session runs on; this machine when left out.
    pub(crate) host: Option<String>,
    /// The worktree the launch makes, or checks out, and starts the session in.
    pub(crate) worktree: Option<LaunchWorktree>,
    /// The repository a start names in place of a path, host/owner/name: the launch finds or
    /// clones it on the machine.
    pub(crate) repository: Option<String>,
    /// What a terminal types at its first prompt and submits.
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

/// Starts a session as [`spawn`] does, in the profile shown now, and tells `then` whether the
/// session it names started or why not. A launch that failed with its session kept counts as
/// started, because its tile shows the failure. Returns that session once its spawn has left for
/// the daemon; a spawn that never left has already told `then` why.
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
    let (agent, kind) = if spawn.agent == CHAT {
        (
            String::new(),
            Some(crate::harness::catalog::CHAT_KIND.to_owned()),
        )
    } else {
        let kind = crate::harness::catalog::launch_kind(&state.facts.harnesses, &spawn.agent);
        (spawn.agent, kind)
    };
    let message = SpawnSessionMessage {
        id: id.clone(),
        cwd: spawn.path,
        agent,
        kind,
        placement: Some(SessionPlacement {
            desktop_id: Some(target.desktop.clone()),
            direction: Some(spawn.direction.wire().into()),
            anchor_pane_id: target.anchor,
            ask_id: None,
            ask_command: None,
            move_check: None,
            chat_sign_in: None,
        }),
        cols: 80,
        rows: 24,
        label: spawn.label,
        yolo_mode: spawn.yolo.then_some(true),
        spawned_from: target.spawned_from,
        host: spawn.host,
        worktree: spawn.worktree,
        repository: spawn.repository,
        command: spawn.command,
        profile_id: state.facts.profiles.selected.clone(),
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

/// Whether `session` has a pane, where its tile shows how its launch goes.
pub(crate) fn placed(state: &State, session: &str) -> bool {
    state
        .facts
        .desktops
        .iter()
        .any(|d| d.panes.iter().any(|p| p.session_id == session))
}

/// Closes the session whose failed launch `by` replaces once `by` has a pane beside it.
pub(crate) fn replace(state: &mut State, by: String, failed: String) {
    state.window.launching.replacing.insert(by, failed);
}

/// Closes the failed launches whose replacements have their panes.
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

/// The start of `by` placed it or ended: a placed one closes the failed launch it replaces, and
/// a refused one leaves that launch as it was.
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

/// Keeps a launcher for the empty desktop on screen, and for one the user left while it stays
/// empty; it takes the keyboard when its desktop comes on screen, nothing covers it and no open
/// drawer has it.
/// Returns whether the launchers changed.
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
            refocus_inline(state, tx);
        } else if arrived {
            refocus_inline(state, tx);
        }
    }
    state.window.launching.kept() != before
}

/// A start with no harness chosen: the toggle asks for one, and a screen reader hears it.
pub(crate) fn ask_for_harness(state: &mut State, which: Which, tx: &mut Tx) {
    if let Some(picker) = state.window.launching.launcher_mut(which) {
        picker.choice.asked = true;
    }
    tx.announce(agents::choose_one(), LiveRegion::Polite);
}
