use std::collections::HashMap;

use attn_client::Facts;
use attn_protocol::{
    LaunchChoices, LaunchStep, RetryLaunchMessage, Session, SessionID, SessionLaunch,
    UnregisterMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Checklist, LaunchCard, Prose, StepMark};
use attn_ui::system::{Button, Look, Size};
use rune::{El, Key, KeyEvent, Tx, col};

use crate::State;
use crate::requests::Answer;

/// How long a launch tile stays quiet after the window first draws it. Every start measured on the
/// Mac ended sooner (F10 on seed s-5pj7w8: 23–874 ms from spawn to spawn_result, n=45), so a start
/// that goes well shows its terminal and never flashes its steps.
const QUIET_S: f64 = 1.0;
/// How often a running step's time moves on.
const TICK_MS: i64 = 1000;

#[derive(Default)]
pub(crate) struct LaunchTiles {
    tiles: HashMap<SessionID, Tile>,
    now_ms: i64,
    revision: u64,
}

struct Tile {
    drawn_at: f64,
    listed: bool,
}

impl LaunchTiles {
    fn drawn(&mut self, session: &SessionID, failed: bool, now: f64, tx: &mut Tx) {
        if self.tiles.contains_key(session) {
            return;
        }
        self.tiles.insert(
            session.clone(),
            Tile {
                drawn_at: now,
                listed: failed,
            },
        );
        if !failed {
            tx.wake_at(now + QUIET_S);
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn listed(&self, session: &SessionID) -> bool {
        self.tiles.get(session).is_some_and(|t| t.listed)
    }
}

pub(crate) fn reads(facts: &Facts, desktop: &attn_protocol::Desktop) -> Vec<String> {
    desktop
        .panes
        .iter()
        .filter_map(|p| launch_of(facts, p.session_id.as_str()))
        .map(|launch| format!("{launch:?}"))
        .collect()
}

pub(crate) fn launch_of<'f>(facts: &'f Facts, session: &str) -> Option<&'f SessionLaunch> {
    facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)
        .and_then(|s| s.launch.as_ref())
}

pub(crate) fn failed(launch: &SessionLaunch) -> Option<&LaunchStep> {
    launch
        .steps
        .iter()
        .find(|s| s.state == attn_protocol::LaunchStepState::Failed)
}

fn running(launch: &SessionLaunch) -> bool {
    launch
        .steps
        .iter()
        .any(|s| s.state == attn_protocol::LaunchStepState::Running)
}

pub(crate) fn poll(
    state: &mut State,
    now: f64,
    vis: &crate::visibility::SurfaceVisibility,
    tx: &mut Tx,
) -> bool {
    if state.window.desk.launch_tiles.tiles.is_empty() {
        return false;
    }
    let wall = state.wall_ms();
    let drawn: Vec<&str> = vis
        .visible_panes(&state.facts)
        .into_iter()
        .map(|p| p.session_id.as_str())
        .collect();
    let facts = &state.facts;
    let tiles = &mut state.window.desk.launch_tiles;
    tiles
        .tiles
        .retain(|session, _| launch_of(facts, session.as_str()).is_some());
    let mut changed = false;
    for (session, tile) in tiles.tiles.iter_mut() {
        if tile.listed || !drawn.contains(&session.as_str()) {
            continue;
        }
        if now >= tile.drawn_at + QUIET_S {
            tile.listed = true;
            changed = true;
        } else {
            tx.wake_at(tile.drawn_at + QUIET_S);
        }
    }
    let counting = tiles.tiles.iter().any(|(session, tile)| {
        tile.listed
            && drawn.contains(&session.as_str())
            && launch_of(facts, session.as_str()).is_some_and(running)
    });
    if counting {
        if changed || wall >= tiles.now_ms + TICK_MS {
            tiles.now_ms = wall;
            changed = true;
        }
        tx.wake_at(now + (tiles.now_ms + TICK_MS - wall).max(1) as f64 / 1000.0);
    }
    if changed {
        tiles.revision += 1;
    }
    changed
}

pub(crate) fn tile(
    session: &Session,
    launch: &SessionLaunch,
    title: &str,
    facts: &Facts,
    tiles: &LaunchTiles,
    t: &Tokens,
) -> El {
    let id = session.id.clone();
    let failure = failed(launch);
    let shows_failure = failure.is_some();
    let root = col()
        .key(format!("launch.{id}"))
        .role("group")
        .label(format!("Starting {title}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, _, tx: &mut Tx| {
            state
                .window
                .desk
                .launch_tiles
                .drawn(&id, shows_failure, tx.clock(), tx);
            tx.live_only();
        });
    if failure.is_none() && !tiles.listed(&session.id) {
        return root;
    }
    let harness = harness_name(session, launch, facts);
    let heading = match failure {
        Some(_) => format!("{harness} did not start"),
        None => format!("Starting {harness}"),
    };
    let card = LaunchCard::new(format!("launch.{}", session.id), heading)
        .place(place(session, facts))
        .steps(steps(session, launch, facts, tiles.now_ms));
    let card = match failure {
        Some(_) => {
            let [retry, change, terminal, close] = actions(session.id.as_str(), t);
            let card = card
                .action(retry)
                .action(change)
                .action(terminal)
                .close(close);
            match made_worktree(session, launch, facts) {
                Some(note) => card.note(note),
                None => card,
            }
        }
        None => card,
    };
    root.child(card.build(t))
}

fn harness_name(session: &Session, launch: &SessionLaunch, facts: &Facts) -> String {
    crate::harness::catalog::by_id(&facts.harnesses, &session.agent)
        .map(|h| h.name.clone())
        .or_else(|| {
            launch
                .steps
                .iter()
                .find(|s| s.kind == attn_protocol::LaunchStepKind::Terminal)
                .and_then(|s| s.label.strip_prefix("Start "))
                .map(str::to_owned)
        })
        .unwrap_or_else(|| session.agent.clone())
}

fn made_worktree(session: &Session, launch: &SessionLaunch, facts: &Facts) -> Option<Prose> {
    let made = launch.made_worktree.as_deref()?;
    let inside = format!("{}/", made.trim_end_matches('/'));
    let used = facts.sessions.iter().any(|other| {
        other.id != session.id
            && other.host.is_none()
            && (other.directory.as_unverified_str() == made
                || other.directory.as_unverified_str().starts_with(&inside))
    });
    let said = if used {
        "Close keeps this worktree while a terminal runs in it:"
    } else {
        "Close removes this worktree and everything in it:"
    };
    Some(Prose::hint(format!("launch.{}.made", session.id), said).code(made.to_owned()))
}

fn place(session: &Session, facts: &Facts) -> String {
    let outpost = crate::desktop::host::outpost_of(session, &facts.outposts);
    [
        Some(session.directory.as_unverified_str().to_owned()),
        outpost,
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn steps(session: &Session, launch: &SessionLaunch, facts: &Facts, now_ms: i64) -> Checklist {
    let warning = crate::outpost::notice(session, facts);
    let mut list = Checklist::new(format!("launch.{}.steps", session.id), "Steps");
    for (i, step) in launch.steps.iter().enumerate() {
        let key = format!("launch.{}.step.{i}", session.id);
        let (mark, time) = match step.state {
            attn_protocol::LaunchStepState::Done => (StepMark::Done, took(step)),
            attn_protocol::LaunchStepState::Running => {
                (StepMark::Running, running_for(step, now_ms))
            }
            attn_protocol::LaunchStepState::Failed => (StepMark::Failed, None),
            attn_protocol::LaunchStepState::Pending
            | attn_protocol::LaunchStepState::Unrecognized(_) => (StepMark::Pending, None),
        };
        list = list.step(key, step.label.clone(), mark, time);
        if mark == StepMark::Running
            && let Some(warning) = &warning
        {
            list = list.warning(warning.said.clone());
        }
        if mark == StepMark::Failed {
            list = list.error(format!("launch.{}.failed", session.id), error_of(step));
        }
    }
    list
}

fn took(step: &LaunchStep) -> Option<String> {
    let started = crate::calendar::ms_of_rfc3339(step.started_at.as_deref()?)?;
    let finished = crate::calendar::ms_of_rfc3339(step.finished_at.as_deref()?)?;
    let ms = (finished - started).max(0);
    Some(match ms {
        0..1000 => format!("{ms} ms"),
        1000..10_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => crate::calendar::duration(ms as f64 / 1000.0),
    })
}

fn running_for(step: &LaunchStep, now_ms: i64) -> Option<String> {
    let started = crate::calendar::ms_of_rfc3339(step.started_at.as_deref()?)?;
    let seconds = ((now_ms - started).max(0) / 1000) as f64;
    Some(crate::calendar::duration(seconds))
}

fn error_of(step: &LaunchStep) -> String {
    step.error
        .clone()
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| format!("{} failed", step.label))
}

fn actions(session: &str, t: &Tokens) -> [El; 4] {
    let (retried, changed, closed) = (session.to_owned(), session.to_owned(), session.to_owned());
    let opened = session.to_owned();
    let retry = Button::new("Retry")
        .look(Look::Primary)
        .size(Size::Compact)
        .keycap("Enter")
        .on_press(move |state: &mut State, tx: &mut Tx| retry(state, &retried, tx))
        .build(t)
        .key(format!("launch.{session}.retry"));
    let change = Button::new("Change…")
        .size(Size::Compact)
        .keycap("C")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::launcher::change(state, &changed, tx)
        })
        .build(t)
        .key(format!("launch.{session}.change"));
    let terminal = Button::new("Open terminal")
        .size(Size::Compact)
        .keycap("T")
        .on_press(move |state: &mut State, tx: &mut Tx| open_terminal(state, &opened, tx))
        .build(t)
        .key(format!("launch.{session}.terminal"));
    let close = Button::new("Close")
        .size(Size::Compact)
        .keycap("Esc")
        .on_press(move |state: &mut State, tx: &mut Tx| close(state, &closed, tx))
        .build(t)
        .key(format!("launch.{session}.close"));
    [retry.into(), change.into(), terminal.into(), close.into()]
}

fn open_terminal(state: &mut State, session: &str, tx: &mut Tx) {
    let Some(failed) = state
        .facts
        .sessions
        .iter()
        .find(|s| s.id.as_str() == session)
    else {
        return;
    };
    let path = failed.directory.as_unverified_str().to_owned();
    let host = failed.host.clone();
    let (desktop, anchor) = state
        .facts
        .desktops
        .iter()
        .find_map(|d| {
            let pane = d.panes.iter().find(|p| p.session_id == session)?;
            Some((d.id.clone(), pane.pane_id.clone()))
        })
        .unzip();
    crate::picker::spawn(
        state,
        crate::picker::Spawn {
            kind: None,
            path,
            agent: crate::picker::TERMINAL.to_owned(),
            yolo: None,
            desktop,
            anchor,
            direction: crate::picker::Direction::Vertical,
            label: None,
            host,
            worktree: None,
            repository: None,
            command: None,
        },
        tx,
    );
}

fn retry(state: &mut State, session: &str, tx: &mut Tx) {
    retry_with(state, session, None, tx);
}

pub(crate) fn retry_with(
    state: &mut State,
    session: &str,
    choices: Option<LaunchChoices>,
    tx: &mut Tx,
) {
    crate::sidebar::actions::turn_ends(state, &SessionID::new(session), false);
    let (asked, id) = (SessionID::new(session), session.to_owned());
    state.ask(
        |request_id| RetryLaunchMessage {
            request_id,
            session_id: asked,
            choices,
            ..RetryLaunchMessage::new()
        },
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let Err(error) = answer.outcome() else {
                return;
            };
            let shown = launch_of(&state.facts, &id)
                .and_then(failed)
                .is_some_and(|step| step.error.as_deref() == Some(error.as_str()));
            if !shown {
                state.window.notify(format!("Could not retry: {error}"), tx);
            }
        },
        tx,
    );
}

pub(crate) fn close(state: &mut State, session: &str, tx: &mut Tx) {
    let sent = state.daemon.send(&UnregisterMessage {
        id: SessionID::new(session),
        ..UnregisterMessage::new()
    });
    if sent.is_err() {
        state.window.notify(
            "Could not close that session: not connected to the daemon".into(),
            tx,
        );
        return;
    }
    crate::sidebar::actions::closing(state, &SessionID::new(session), tx);
}

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
        return false;
    }
    let Some(session) = held_failure(state) else {
        return false;
    };
    match ev.key {
        Key::Enter if !ev.mods.shift => retry(state, &session, tx),
        Key::Text(ref t) if t.eq_ignore_ascii_case("c") => {
            crate::launcher::change(state, &session, tx)
        }
        Key::Text(ref t) if t.eq_ignore_ascii_case("t") => open_terminal(state, &session, tx),
        Key::Escape if !ev.mods.shift => close(state, &session, tx),
        _ => return false,
    }
    true
}

pub(crate) fn is_held_failure(state: &State) -> bool {
    held_failure(state).is_some()
}

fn held_failure(state: &State) -> Option<String> {
    if !state.window.tiles_in_front() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == holder.desktop)?;
    let pane = desktop.panes.iter().find(|p| p.pane_id == holder.pane)?;
    launch_of(&state.facts, &pane.session_id)
        .and_then(failed)
        .map(|_| pane.session_id.clone())
}
