//! A failed move check's fix: a shell on the move's target, under the check, with the command the
//! daemon named typed and not run. The check holds the shell until a check run of that machine
//! finds it passing or a move starts.

use attn_protocol::{HomeMoveCheck, SpawnSessionMessage, TerminalBinding};
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Stack};
use attn_ui::system::{Button, Look, Size, Type, words};
use rune::{El, Tx, col};

use crate::State;
use crate::action::Action;
use crate::held_shell::{self, Owner, Shown};

fn owner(machine: &str, check: &str) -> Owner {
    Owner::MoveCheck {
        machine: machine.to_owned(),
        check: check.to_owned(),
    }
}

/// The owners of the fix shells under the checks Settings shows.
pub(crate) fn owners_shown(state: &State) -> Vec<Owner> {
    if !crate::settings::is_open(state)
        || state.window.settings.section != crate::settings::Section::Machines
    {
        return Vec::new();
    }
    let Some((machine, checks)) = super::checked_move(state) else {
        return Vec::new();
    };
    (checks.iter())
        .filter(|c| !c.ok && c.fix.is_some())
        .map(|c| owner(machine, &c.name))
        .collect()
}

/// Opens the fix of check `check` of the move to `machine` in a shell there, or shows the one
/// open, and focuses it.
fn open(state: &mut State, machine: &str, check: &HomeMoveCheck, tx: &mut Tx) {
    let Some(command) = check.fix.clone() else {
        return;
    };
    let spawn = SpawnSessionMessage {
        id: uuid::Uuid::new_v4().to_string(),
        agent: "shell".into(),
        host: Some(machine.to_owned()),
        cwd: "~".into(),
        typed: Some(command),
        cols: 80,
        rows: 24,
        profile_id: state.facts.profiles.selected.clone(),
        ..SpawnSessionMessage::new()
    };
    held_shell::open(state, owner(machine, &check.name), spawn, tx);
}

fn check_key(state: &State, check: &str, name: &str) -> Option<String> {
    let (machine, _) = super::checked_move(state)?;
    Some(format!(
        "{}.move.check.{check}.{name}",
        super::row_key(machine)
    ))
}

/// A new check run forgets the fix shells the home refused, which named the run before it.
pub(super) fn forget_refusals(state: &mut State) {
    held_shell::forget_refusals(state, |owner| matches!(owner, Owner::MoveCheck { .. }));
}

/// The Settings chord hands the keyboard back to the checks, at the fix's Close terminal.
pub(crate) fn hand_back(state: &State, check: &str, tx: &mut Tx) {
    if let Some(close) = check_key(state, check, "close") {
        tx.focus(close, false);
    }
}

/// A fix's command finished cleanly: the checks run again.
pub(crate) fn finished_cleanly(state: &mut State, tx: &mut Tx) {
    if let Some((machine, name)) = super::checked_machine(state) {
        super::check_move(state, &machine, &name, tx);
    }
}

/// Ends the fix shell of check `check` of the move to `machine`.
fn close(state: &mut State, machine: &str, check: &str, tx: &mut Tx) {
    let closed = owner(machine, check);
    held_shell::close(state, |owner| *owner == closed, tx);
    if let Some(open) = check_key(state, check, "open") {
        tx.focus(open, false);
    }
}

/// Ends every fix shell of a move to `machine`, as its Cancel does.
pub(super) fn close_all(state: &mut State, machine: &str, tx: &mut Tx) {
    held_shell::close(
        state,
        |owner| matches!(owner, Owner::MoveCheck { machine: m, .. } if m == machine),
        tx,
    );
}

fn hint(state: &State, binding: &TerminalBinding, owner: &Owner) -> String {
    match held_shell::last_exit(state, binding) {
        Some(Some(0)) => "Done.".to_owned(),
        Some(Some(code)) => format!("It exited with {code}."),
        _ if state.window.shells.holds_keys(owner) => {
            match state.keymap.binding(&Action::UiOpenSettings) {
                Some(chord) => format!(
                    "Press Enter to run it. {} goes back to the checks.",
                    state.keymap.label(chord)
                ),
                None => "Press Enter to run it.".to_owned(),
            }
        }
        _ => "Click the terminal to type in it.".to_owned(),
    }
}

/// What a failed check with a fix shows beside and under its line: Open in terminal, or the fix
/// shell with its place, what to do next and Close terminal.
pub(super) fn under(
    state: &State,
    machine: &str,
    key: &str,
    check: &HomeMoveCheck,
    scale: f32,
    t: &Tokens,
) -> Option<(Option<El>, Option<El>)> {
    check.fix.as_ref()?;
    let part = |name: &str| format!("{key}.check.{}.{name}", check.name);
    let owner = owner(machine, &check.name);
    let shown = held_shell::shown(&state.facts, &state.window.shells, &owner);
    let binding = match shown {
        Shown::Held(binding) => Some(binding),
        _ => None,
    };
    let screen = match shown {
        Shown::Held(binding) => held_shell::holding_keys(
            held_shell::terminal(state, &owner, binding, scale, t),
            &owner,
        ),
        Shown::Starting => held_shell::holding_keys(
            words("Starting a shell…", Type::Small, t.text_tertiary).key(part("starting")),
            &owner,
        ),
        Shown::Refused(why) => {
            let said = format!(
                "Could not open a shell on {}: {why}",
                super::machine_title(state, machine)
            );
            let refused = (words(said.clone(), Type::Small, t.warning))
                .key(part("refused"))
                .label(said)
                .wrap();
            return Some((
                Some(open_button(machine, check, part("open"), t)),
                Some(refused),
            ));
        }
        Shown::None => return Some((Some(open_button(machine, check, part("open"), t)), None)),
    };
    let (machine, name) = (machine.to_owned(), check.name.clone());
    let place = binding
        .and_then(|b| state.facts.sessions.iter().find(|s| s.id == b.session_id))
        .map(|s| {
            format!(
                "{} · {}",
                super::machine_title(state, &machine),
                s.directory
            )
        })
        .unwrap_or_default();
    let bar = Inline::loose()
        .key(part("bar"))
        .w_full()
        .child(
            words(place, Type::Mono, t.text_tertiary)
                .key(part("place"))
                .min_w(0.0)
                .shrink()
                .truncate(),
        )
        .children(binding.map(|binding| {
            words(hint(state, binding, &owner), Type::Small, t.text_secondary)
                .key(part("hint"))
                .min_w(0.0)
                .shrink()
        }))
        .child(El::from(
            Button::new("Close terminal")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    close(state, &machine, &name, tx)
                })
                .build(t)
                .key(part("close")),
        ));
    let shell = Stack::tight()
        .key(part("shell"))
        .w_full()
        .child(col().w_full().h(320.0).border(1.0, t.border).child(screen))
        .child(bar);
    Some((None, Some(shell)))
}

fn open_button(machine: &str, check: &HomeMoveCheck, key: String, t: &Tokens) -> El {
    let (machine, check) = (machine.to_owned(), check.clone());
    Button::new("Open in terminal")
        .size(Size::Compact)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open(state, &machine, &check, tx))
        .build(t)
        .key(key)
        .into()
}
