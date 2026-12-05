//! A shell embedded in a page in place of a pane. Its owner names what holds the shell's
//! terminal, the home binds the terminal to that owner, and the page draws the held terminal
//! where the owner shows it. The owner's element takes the keyboard while it has focus.

use std::collections::{HashMap, HashSet};

use attn_protocol::{
    ChatSignInPlace, SessionPlacement, SpawnSessionMessage, TerminalBinding, UnregisterMessage,
};
use attn_ui::Tokens;
use rune::{El, Tx, col};

use crate::State;
use crate::requests::Answer;

const MOVE_CHECK: &str = "settings.machines.fix.terminal";
const SIGN_IN: &str = "chat.sign_in.terminal";

/// What holds an embedded shell's terminal in place of a pane.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    /// The failed check named `check` of a home move to `machine`.
    MoveCheck { machine: String, check: String },
    /// The sign-in to `provider` of the chat harness `agent` on `host`, empty for the home.
    SignIn {
        host: String,
        agent: String,
        provider: String,
    },
}

impl Owner {
    /// The owner of the shell `binding` holds, when an owner holds one.
    fn of(facts: &attn_client::Facts, binding: &TerminalBinding) -> Option<Owner> {
        let session = (facts.sessions.iter()).find(|s| s.id == binding.session_id)?;
        if let Some(sign_in) = &binding.chat_sign_in {
            return Some(Owner::SignIn {
                host: session.host.clone().unwrap_or_default(),
                agent: sign_in.agent.clone(),
                provider: sign_in.provider.clone(),
            });
        }
        let check = binding.move_check.clone()?;
        let machine = session.host.clone()?;
        Some(Owner::MoveCheck { machine, check })
    }

    /// Whether an owner holds the shell of `binding`, before the window knows its session.
    fn holds(binding: &TerminalBinding) -> bool {
        binding.move_check.is_some() || binding.chat_sign_in.is_some()
    }

    /// The key of the element that holds the keyboard for the owner's shell.
    pub(crate) fn terminal_key(&self) -> String {
        match self {
            Owner::MoveCheck { check, .. } => format!("{MOVE_CHECK}.{check}"),
            Owner::SignIn {
                host,
                agent,
                provider,
            } => format!("{SIGN_IN}.{host}.{agent}.{provider}"),
        }
    }

    fn placement(&self) -> SessionPlacement {
        match self {
            Owner::MoveCheck { check, .. } => SessionPlacement {
                move_check: Some(check.clone()),
                ..SessionPlacement::default()
            },
            Owner::SignIn {
                agent, provider, ..
            } => SessionPlacement {
                chat_sign_in: Some(ChatSignInPlace {
                    agent: agent.clone(),
                    provider: provider.clone(),
                }),
                ..SessionPlacement::default()
            },
        }
    }
}

/// Whether the focused element is an embedded shell's.
pub(crate) fn focused(key: Option<&str>) -> bool {
    key.is_some_and(|key| key.starts_with(MOVE_CHECK) || key.starts_with(SIGN_IN))
}

#[derive(Default)]
pub(crate) struct Shells {
    /// The owner whose shell has focus, and so the keyboard: its focus sets it, its blur clears
    /// it.
    keys: Option<Owner>,
    /// By owner, the shells this window asked for that the home holds no binding of yet, and
    /// those the home refused since the owner last forgot its refusals.
    starting: HashMap<Owner, Spawn>,
    /// The shells closed from this window, until the home holds no binding of them and none of
    /// them still starts.
    closed: HashSet<String>,
    /// The shells closed from this window before the home bound them, which end once it does.
    closed_starting: HashSet<String>,
    /// The last finished command of each embedded terminal that this window heard.
    heard: HashMap<String, u64>,
    /// The embedded terminals drawn at the last poll.
    drawing: Vec<String>,
}

enum Spawn {
    Starting(String),
    Refused(String),
}

/// What an owner's shell shows now.
pub(crate) enum Shown<'f> {
    Held(&'f TerminalBinding),
    Starting,
    Refused(&'f str),
    None,
}

fn shells(state: &mut State) -> &mut Shells {
    &mut state.window.shells
}

/// The shell that `owner` holds.
pub(crate) fn held<'f>(state: &'f State, owner: &Owner) -> Option<&'f TerminalBinding> {
    held_in(&state.facts, &state.window.shells, owner)
}

fn held_in<'f>(
    facts: &'f attn_client::Facts,
    shells: &Shells,
    owner: &Owner,
) -> Option<&'f TerminalBinding> {
    (facts.held_terminals.iter()).find(|b| {
        !shells.closed.contains(&b.session_id) && Owner::of(facts, b).as_ref() == Some(owner)
    })
}

/// What `owner`'s shell shows now.
pub(crate) fn shown<'f>(
    facts: &'f attn_client::Facts,
    shells: &'f Shells,
    owner: &Owner,
) -> Shown<'f> {
    if let Some(binding) = held_in(facts, shells, owner) {
        return Shown::Held(binding);
    }
    match shells.starting.get(owner) {
        Some(Spawn::Starting(_)) => Shown::Starting,
        Some(Spawn::Refused(why)) => Shown::Refused(why),
        None => Shown::None,
    }
}

/// The shells the window shows now, by their owners' pages.
fn on_screen(state: &State) -> Vec<&TerminalBinding> {
    (crate::settings::machines::fix::owners_shown(state).into_iter())
        .chain(crate::setup::shells_shown(state))
        .filter_map(|owner| held(state, &owner))
        .collect()
}

/// The shells the window keeps attached: those it shows, and every sign-in shell whose sign-in
/// runs, whose exit the window must hear while no setup draws it.
fn attached(state: &State) -> Vec<&TerminalBinding> {
    (crate::settings::machines::fix::owners_shown(state).into_iter())
        .chain(crate::setup::shells_running(state))
        .filter_map(|owner| held(state, &owner))
        .collect()
}

pub(crate) fn drawn_terminals<'f>(
    state: &State,
    facts: &'f attn_client::Facts,
) -> Vec<crate::terminal::Drawn<'f>> {
    let shown: Vec<String> = (attached(state).iter())
        .map(|b| b.terminal_id.clone())
        .collect();
    (facts.held_terminals.iter())
        .filter(|b| shown.contains(&b.terminal_id))
        .map(|b| crate::terminal::Drawn {
            runtime: &b.terminal_id,
            session: &b.session_id,
            kind: "shell",
        })
        .collect()
}

/// The embedded terminal that holds the keyboard, while its owner's page shows it.
pub(crate) fn keys_terminal(state: &State) -> Option<String> {
    let keys = state.window.shells.keys.as_ref()?;
    (on_screen(state).into_iter())
        .find(|b| Owner::of(&state.facts, b).as_ref() == Some(keys))
        .map(|b| b.terminal_id.clone())
}

/// Whether an embedded shell holds the keyboard, or will once it starts.
pub(crate) fn holds(state: &State) -> bool {
    state.window.shells.keys.is_some()
}

impl Shells {
    /// Whether `owner`'s shell holds the keyboard, or will once it starts.
    pub(crate) fn holds_keys(&self, owner: &Owner) -> bool {
        self.keys.as_ref() == Some(owner)
    }

    /// The owner whose shell holds the keyboard, or will once it starts.
    pub(crate) fn holding(&self) -> Option<&Owner> {
        self.keys.as_ref()
    }
}

/// A paste types into the embedded shell that holds the keyboard.
pub(crate) fn paste(state: &mut State, content: &rune::ClipboardContent, tx: &mut Tx) {
    if focused(tx.focused()) {
        crate::keys::on_paste(state, content, tx);
    }
}

/// Opens a shell for `owner` from `spawn`, placed as the owner's, and focuses it; or focuses
/// the one it holds.
pub(crate) fn open(state: &mut State, owner: Owner, spawn: SpawnSessionMessage, tx: &mut Tx) {
    if held(state, &owner).is_some() {
        return tx.focus(owner.terminal_key(), false);
    }
    let session = spawn.id.clone();
    let spawn = SpawnSessionMessage {
        placement: Some(owner.placement()),
        ..spawn
    };
    (shells(state).starting).insert(owner.clone(), Spawn::Starting(session.clone()));
    tx.focus(owner.terminal_key(), false);
    state.ask_as(
        session.clone(),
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

/// Forgets the refusals of the owners `which` names.
pub(crate) fn forget_refusals(state: &mut State, which: impl Fn(&Owner) -> bool) {
    (shells(state).starting)
        .retain(|owner, spawn| !(which(owner) && matches!(spawn, Spawn::Refused(_))));
}

fn unregister(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    let sent = (state.daemon)
        .send(&UnregisterMessage {
            id: session.to_owned(),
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

fn end(state: &mut State, session: String, tx: &mut Tx) {
    if unregister(state, &session, tx) {
        shells(state).closed.insert(session);
    }
}

/// Ends a shell whose spawn the home has not bound yet, once it does: the home knows no such
/// session to end before that.
fn close_spawn(state: &mut State, spawn: Spawn) {
    if let Spawn::Starting(session) = spawn {
        let shells = shells(state);
        shells.closed_starting.insert(session.clone());
        shells.closed.insert(session);
    }
}

/// Ends the shell of each owner `which` names, held or starting.
pub(crate) fn close(state: &mut State, which: impl Fn(&Owner) -> bool, tx: &mut Tx) {
    let held: Vec<String> = (state.facts.held_terminals.iter())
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

/// Keeps the embedded terminals the window shows attached, forgets what the home's bindings
/// settled, and tells each owner whose shell's command finished how it exited; whether anything
/// changed.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    let bound: Vec<(String, String)> = (state.facts.held_terminals.iter())
        .filter(|b| Owner::holds(b))
        .map(|b| (b.session_id.clone(), b.terminal_id.clone()))
        .collect();
    let is_bound = |session: &str| bound.iter().any(|(s, _)| s == session);
    let kept = shells(state);
    let before = (kept.starting.len(), kept.closed.len());
    (kept.starting).retain(|_, spawn| !matches!(spawn, Spawn::Starting(s) if is_bound(s)));
    let bound_since_closed: Vec<String> = (kept.closed_starting.iter())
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
    let drawing: Vec<(String, Option<Owner>)> = (attached(state).iter())
        .map(|b| (b.terminal_id.clone(), Owner::of(&state.facts, b)))
        .collect();
    let terminals: Vec<String> = drawing.iter().map(|(t, _)| t.clone()).collect();
    if shells(state).drawing != terminals {
        shells(state).drawing = terminals;
        crate::follow_terminals(state, tx);
        changed = true;
    }
    let mut finished = Vec::new();
    for (terminal, owner) in drawing {
        let Some((block, exit)) = state.terminals.last_exit(&terminal) else {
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
        if let Owner::SignIn {
            host,
            agent,
            provider,
        } = owner
        {
            let provider = crate::accounts::Provider {
                host,
                agent,
                id: provider,
            };
            crate::accounts::shell_exited(state, provider, exit, tx);
        }
    }
    changed
}

/// The owner's page takes the keyboard back from its shell.
pub(crate) fn hand_back(state: &mut State, tx: &mut Tx) -> bool {
    let Some(owner) = state.window.shells.keys.clone() else {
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

/// How the last command the shell ran exited: none while nothing ran, a code once one did.
pub(crate) fn last_exit(state: &State, binding: &TerminalBinding) -> Option<Option<i32>> {
    (state.terminals.last_exit(&binding.terminal_id)).map(|(_, exit)| exit)
}

/// The held terminal of `binding`, drawn for `owner`.
pub(crate) fn terminal(
    state: &State,
    owner: &Owner,
    binding: &TerminalBinding,
    scale: f32,
    t: &Tokens,
) -> El {
    crate::desktop::ask_terminal(
        state,
        (&binding.terminal_id, &binding.session_id),
        state.window.shells.holds_keys(owner),
        scale,
        t,
    )
}

/// The element that holds the keyboard for `owner`'s shell while it has focus, however focus
/// got there: every key the owner does not take back goes to the shell, and a press in it
/// focuses it.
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
        .on_press_within(move |_: &mut State, tx: &mut Tx| tx.focus(pressed.clone(), false))
        .on_focus_change(move |state: &mut State, now_focused, _: &mut Tx| {
            if now_focused {
                shells(state).keys = Some(focused.clone());
            } else {
                shells(state).keys.take_if(|keys| *keys == blurred);
            }
        })
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(shown.w_full().grow(1.0).min_h(0.0))
}
