use std::collections::{HashMap, HashSet};

use attn_protocol::{
    ChatSignInPlace, SessionID, SessionPlacement, SpawnSessionMessage, TerminalBinding, TerminalID,
    UnregisterMessage,
};
use attn_ui::Tokens;
use rune::{El, Tx, col};

use crate::State;
use crate::requests::Answer;

const MOVE_CHECK: &str = "settings.machines.fix.terminal";
const SIGN_IN: &str = "chat.sign_in.terminal";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    MoveCheck { machine: String, check: String },
    SignIn { host: String, agent: String },
}

impl Owner {
    fn of(facts: &attn_client::Facts, binding: &TerminalBinding) -> Option<Owner> {
        let session = (facts.sessions.iter()).find(|s| s.id == binding.session_id)?;
        if let Some(sign_in) = &binding.chat_sign_in {
            return Some(Owner::SignIn {
                host: session.host.clone().unwrap_or_default(),
                agent: sign_in.agent.clone(),
            });
        }
        let check = binding.move_check.clone()?;
        let machine = session.host.clone()?;
        Some(Owner::MoveCheck { machine, check })
    }

    fn holds(binding: &TerminalBinding) -> bool {
        binding.move_check.is_some() || binding.chat_sign_in.is_some()
    }

    pub(crate) fn terminal_key(&self) -> String {
        match self {
            Owner::MoveCheck { check, .. } => format!("{MOVE_CHECK}.{check}"),
            Owner::SignIn { host, agent } => format!("{SIGN_IN}.{host}.{agent}"),
        }
    }

    fn placement(&self) -> SessionPlacement {
        match self {
            Owner::MoveCheck { check, .. } => SessionPlacement {
                move_check: Some(check.clone()),
                ..SessionPlacement::default()
            },
            Owner::SignIn { agent, .. } => SessionPlacement {
                chat_sign_in: Some(ChatSignInPlace {
                    agent: agent.clone(),
                }),
                ..SessionPlacement::default()
            },
        }
    }
}

pub(crate) fn focused(key: Option<&str>) -> bool {
    key.is_some_and(|key| key.starts_with(MOVE_CHECK) || key.starts_with(SIGN_IN))
}

#[derive(Default)]
pub(crate) struct Shells {
    starting: HashMap<Owner, Spawn>,
    closed: HashSet<SessionID>,
    closed_starting: HashSet<SessionID>,
    heard: HashMap<TerminalID, u64>,
    drawing: Vec<TerminalID>,
}

enum Spawn {
    Unsized(Box<SpawnSessionMessage>),
    Starting(SessionID),
    Refused(String),
}

pub(crate) enum Shown<'f> {
    Held(&'f TerminalBinding),
    Starting,
    Refused(&'f str),
    None,
}

fn shells(state: &mut State) -> &mut Shells {
    &mut state.window.shells
}

pub(crate) fn held<'f>(state: &'f State, owner: &Owner) -> Option<&'f TerminalBinding> {
    held_in(&state.facts, &state.window.shells, owner)
}

fn held_binding<'f>(
    facts: &'f attn_client::Facts,
    closed: &HashSet<SessionID>,
    owner: &Owner,
) -> Option<&'f TerminalBinding> {
    (facts.held_terminals.iter())
        .find(|b| !closed.contains(&b.session_id) && Owner::of(facts, b).as_ref() == Some(owner))
}

fn held_in<'f>(
    facts: &'f attn_client::Facts,
    shells: &Shells,
    owner: &Owner,
) -> Option<&'f TerminalBinding> {
    held_binding(facts, &shells.closed, owner)
}

pub(crate) fn shown<'f>(
    facts: &'f attn_client::Facts,
    shells: &'f Shells,
    owner: &Owner,
) -> Shown<'f> {
    if let Some(binding) = held_in(facts, shells, owner) {
        return Shown::Held(binding);
    }
    match shells.starting.get(owner) {
        Some(Spawn::Unsized(_) | Spawn::Starting(_)) => Shown::Starting,
        Some(Spawn::Refused(why)) => Shown::Refused(why),
        None => Shown::None,
    }
}

fn on_screen(state: &State) -> Vec<&TerminalBinding> {
    (crate::settings::machines::fix::owners_shown(state).into_iter())
        .chain(crate::setup::shells_shown(state))
        .filter_map(|owner| held(state, &owner))
        .collect()
}

fn attached(state: &State) -> Vec<&TerminalBinding> {
    (crate::settings::machines::fix::owners_shown(state).into_iter())
        .chain(crate::setup::shells_running(state))
        .filter_map(|owner| held(state, &owner))
        .collect()
}

pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f attn_client::Facts,
    _vis: &crate::visibility::SurfaceVisibility,
) -> Vec<crate::terminal::Drawn<'f>> {
    if state.window.tile.is_some() {
        return Vec::new();
    }
    let shown: Vec<&TerminalID> = (attached(state).iter()).map(|b| &b.terminal_id).collect();
    (facts.held_terminals.iter())
        .filter(|b| shown.contains(&&b.terminal_id))
        .map(|b| crate::terminal::Drawn {
            runtime: b.terminal_id.as_str(),
            session: b.session_id.as_str(),
            kind: "shell",
        })
        .collect()
}

pub(crate) fn keys_terminal(state: &State) -> Option<String> {
    let keys = state.window.ephemeral.focus.held_shell()?;
    (on_screen(state).into_iter())
        .find(|b| Owner::of(&state.facts, b).as_ref() == Some(keys))
        .map(|b| b.terminal_id.as_str().to_owned())
}

pub(crate) fn holds_keys(state: &State, owner: &Owner) -> bool {
    state.window.ephemeral.focus.held_shell() == Some(owner)
}

pub(crate) fn holding(state: &State) -> Option<&Owner> {
    state.window.ephemeral.focus.held_shell()
}

pub(crate) fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && (word.chars()).all(|c| c.is_ascii_alphanumeric() || "_-./:@%+=,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

pub(crate) fn paste(state: &mut State, content: &rune::ClipboardContent, tx: &mut Tx) {
    if focused(tx.focused()) {
        crate::keys::on_paste(state, content, tx);
    }
}

fn send_spawn(state: &mut State, owner: Owner, spawn: SpawnSessionMessage, tx: &mut Tx) {
    let session = spawn.id.clone();
    let spawn = SpawnSessionMessage {
        placement: Some(owner.placement()),
        ..spawn
    };
    (shells(state).starting).insert(owner.clone(), Spawn::Starting(session.clone()));
    state.ask_as(
        session.as_str().to_owned(),
        &spawn,
        move |state: &mut State, answer, _: &mut Tx| {
            let dropped = matches!(answer, Answer::Dropped);
            let Err(why) = answer.outcome() else {
                return;
            };
            let shells = shells(state);
            if !shells.closed_starting.contains(&session) {
                shells.starting.insert(owner, Spawn::Refused(why));
            } else if !dropped {
                shells.closed_starting.remove(&session);
            }
        },
        tx,
    );
}

pub(crate) fn open(state: &mut State, owner: Owner, spawn: SpawnSessionMessage, tx: &mut Tx) {
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state
        .window
        .ephemeral
        .focus
        .push_held_shell(owner.clone(), ret);
    if held(state, &owner).is_some() {
        return tx.focus_and_reveal(owner.terminal_key(), false);
    }
    tx.focus_and_reveal(owner.terminal_key(), false);
    send_spawn(state, owner, spawn, tx);
}

pub(crate) fn open_sized(state: &mut State, owner: Owner, spawn: SpawnSessionMessage, tx: &mut Tx) {
    if crate::setup::shells_shown(state).contains(&owner) {
        let ret = crate::focus::FocusReturn::from_tx(tx);
        state
            .window
            .ephemeral
            .focus
            .push_held_shell(owner.clone(), ret);
        tx.focus_and_reveal(owner.terminal_key(), false);
    }
    if held(state, &owner).is_some() {
        return;
    }
    (shells(state).starting).insert(owner, Spawn::Unsized(Box::new(spawn)));
}

pub(crate) fn start_sized(
    state: &mut State,
    owner: &Owner,
    (w, h): (f32, f32),
    scale: f32,
    tx: &mut Tx,
) {
    if w <= 0.0
        || h <= 0.0
        || held(state, owner).is_some()
        || !matches!(
            state.window.shells.starting.get(owner),
            Some(Spawn::Unsized(_))
        )
    {
        tx.live_only();
        return;
    }
    let Some(Spawn::Unsized(mut spawn)) = shells(state).starting.remove(owner) else {
        tx.live_only();
        return;
    };
    let (cols, rows) = state.terminals.metrics().fit(w, h, scale);
    spawn.cols = cols.into();
    spawn.rows = rows.into();
    send_spawn(state, owner.clone(), *spawn, tx);
}

pub(crate) fn forget_refusals(state: &mut State, which: impl Fn(&Owner) -> bool) {
    (shells(state).starting)
        .retain(|owner, spawn| !(which(owner) && matches!(spawn, Spawn::Refused(_))));
}

fn unregister(state: &mut State, session: &SessionID, tx: &mut Tx) -> bool {
    let sent = (state.daemon)
        .send(&UnregisterMessage {
            id: session.clone(),
            ..UnregisterMessage::new()
        })
        .is_ok();
    if !sent {
        state.window.notify(
            "Could not end that terminal: not connected to the daemon".into(),
            tx,
        );
    }
    sent
}

fn end(state: &mut State, session: SessionID, tx: &mut Tx) {
    if unregister(state, &session, tx) {
        shells(state).closed.insert(session);
    }
}

fn close_spawn(state: &mut State, spawn: Spawn) {
    if let Spawn::Starting(session) = spawn {
        let shells = shells(state);
        shells.closed_starting.insert(session.clone());
        shells.closed.insert(session);
    }
}

pub(crate) fn close(state: &mut State, which: impl Fn(&Owner) -> bool, tx: &mut Tx) {
    let held: Vec<SessionID> = (state.facts.held_terminals.iter())
        .filter(|b| !state.window.shells.closed.contains(&b.session_id))
        .filter(|b| Owner::of(&state.facts, b).is_some_and(|owner| which(&owner)))
        .map(|b| b.session_id.clone())
        .collect();
    let starting = &mut shells(state).starting;
    let owners: Vec<Owner> = starting.keys().filter(|o| which(o)).cloned().collect();
    let spawns: Vec<Spawn> = (owners.iter())
        .filter_map(|owner| starting.remove(owner))
        .collect();
    for spawn in spawns {
        close_spawn(state, spawn);
    }
    for session in held {
        end(state, session, tx);
    }
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    let bound: Vec<(SessionID, TerminalID)> = (state.facts.held_terminals.iter())
        .filter(|b| Owner::holds(b))
        .map(|b| (b.session_id.clone(), b.terminal_id.clone()))
        .collect();
    let is_bound = |session: &SessionID| bound.iter().any(|(s, _)| s == session);
    let facts = &state.facts;
    let kept = &mut state.window.shells;
    let before = (kept.starting.len(), kept.closed.len());
    let closed = &kept.closed;
    (kept.starting).retain(|owner, spawn| match spawn {
        Spawn::Starting(s) => !is_bound(s),
        Spawn::Unsized(_) => held_binding(facts, closed, owner).is_none(),
        Spawn::Refused(_) => true,
    });
    let bound_since_closed: Vec<SessionID> = (kept.closed_starting.iter())
        .filter(|session| is_bound(session))
        .cloned()
        .collect();
    for session in &bound_since_closed {
        kept.closed_starting.remove(session);
    }
    let closed_starting = &kept.closed_starting;
    (kept.closed).retain(|session| is_bound(session) || closed_starting.contains(session));
    kept.heard
        .retain(|terminal, _| bound.iter().any(|(_, t)| t == terminal));
    let mut changed = before != (kept.starting.len(), kept.closed.len());
    for session in bound_since_closed {
        if !unregister(state, &session, tx) {
            shells(state).closed.remove(&session);
        }
    }
    let drawing: Vec<(TerminalID, Option<Owner>)> = (attached(state).iter())
        .map(|b| (b.terminal_id.clone(), Owner::of(&state.facts, b)))
        .collect();
    let terminals: Vec<TerminalID> = drawing.iter().map(|(t, _)| t.clone()).collect();
    if shells(state).drawing != terminals {
        shells(state).drawing = terminals;
        crate::follow_terminals(state, tx);
        changed = true;
    }
    let mut finished = Vec::new();
    for (terminal, owner) in drawing {
        let Some((block, exit)) = state.terminals.last_exit(terminal.as_str()) else {
            continue;
        };
        if shells(state).heard.insert(terminal, block) != Some(block) {
            changed = true;
            finished.extend(owner.map(|owner| (owner, exit)));
        }
    }
    if finished
        .iter()
        .any(|(owner, exit)| matches!(owner, Owner::MoveCheck { .. }) && *exit == Some(0))
    {
        crate::settings::machines::fix::finished_cleanly(state, tx);
    }
    for (owner, exit) in finished {
        if let Owner::SignIn { host, agent } = owner {
            crate::accounts::shell_exited(
                state,
                crate::accounts::Harness { host, agent },
                exit,
                tx,
            );
        }
    }
    changed
}

pub(crate) fn hand_back(state: &mut State, tx: &mut Tx) -> bool {
    let Some((owner, _)) = state.window.ephemeral.focus.pop_held_shell() else {
        return false;
    };
    match owner {
        Owner::MoveCheck { check, .. } => {
            crate::settings::machines::fix::hand_back(state, &check, tx)
        }
        Owner::SignIn { .. } => crate::setup::hand_back(state, &owner, tx),
    }
    true
}

pub(crate) fn last_exit(state: &State, binding: &TerminalBinding) -> Option<Option<i32>> {
    (state.terminals.last_exit(binding.terminal_id.as_str())).map(|(_, exit)| exit)
}

pub(crate) fn terminal(
    state: &State,
    owner: &Owner,
    binding: &TerminalBinding,
    scale: f32,
    t: &Tokens,
) -> El {
    crate::desktop::ask_terminal(
        state,
        (binding.terminal_id.as_str(), binding.session_id.as_str()),
        holds_keys(state, owner),
        scale,
        t,
    )
}

pub(crate) fn holding_keys(shown: El, owner: &Owner) -> El {
    let key = owner.terminal_key();
    let (pressed, focused, blurred) = (key.clone(), owner.clone(), owner.clone());
    col()
        .key(key)
        .role("group")
        .label("Terminal")
        .focusable(true)
        .no_focus_ring()
        .on_key(|state: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            crate::keys::on_key(state, ev, tx) || !matches!(ev.key, rune::Key::Modifier { .. })
        })
        .on_press_within(move |_: &mut State, tx: &mut Tx| {
            tx.focus_and_reveal(pressed.clone(), false)
        })
        .on_focus_change(move |state: &mut State, now_focused, tx: &mut Tx| {
            if now_focused {
                let ret = crate::focus::FocusReturn::from_tx(tx);
                state
                    .window
                    .ephemeral
                    .focus
                    .push_held_shell(focused.clone(), ret);
            } else {
                state.window.ephemeral.focus.leave_held_shell(&blurred);
            }
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(shown.w_full().grow(1.0).min_h(0.0))
}
