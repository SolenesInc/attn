use attn_protocol::{ProfileID, SenderPairDecideMessage, SenderPairingRequest, SendersGetMessage};
use attn_ui::blocks::{Actions, MatchCode, Notice};
use attn_ui::system::{Button, Look};
use attn_ui::{Dialog, Tokens};
use rune::{El, Key, KeyEvent, Mods, Tx};

use crate::State;

const KEY: &str = "sender-pairing";
const DENY: &str = "sender-pairing.deny";
const ALLOW: &str = "sender-pairing.allow";

#[derive(Default)]
pub(crate) struct SenderPairing {
    shown: Option<String>,
    expected_profile_id: Option<String>,
    deciding: bool,
    refused: Option<String>,
}

impl SenderPairing {
    pub(crate) fn is_shown(&self) -> bool {
        self.shown.is_some()
    }
}

fn waiting(state: &State) -> Option<&SenderPairingRequest> {
    state
        .window
        .tile
        .is_none()
        .then(|| state.facts.sender_pairing.as_ref().as_ref())
        .flatten()
}

pub(crate) fn connected(state: &mut State) {
    let _ = state.daemon.send(&SendersGetMessage::new());
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let request = waiting(state).map(|r| r.id.clone());
    if state.window.sender_pairing.shown == request {
        return;
    }
    let was_shown = state.window.sender_pairing.shown.is_some();
    let expected_profile_id = request
        .is_some()
        .then(|| state.facts.profiles.selected.clone())
        .filter(|id| !id.is_empty());
    state.window.sender_pairing = SenderPairing {
        shown: request.clone(),
        expected_profile_id,
        ..SenderPairing::default()
    };
    match (was_shown, request.is_some()) {
        (false, true) => {
            let ret = crate::focus::FocusReturn::from_tx(tx);
            state.window.open_overlay_focus(
                crate::focus::Overlay::SenderPairing,
                DENY,
                true,
                ret,
                tx,
            );
        }
        (true, true) => {
            state
                .window
                .focus_overlay(crate::focus::Overlay::SenderPairing, DENY, true, tx);
        }
        (true, false) => {
            state
                .window
                .pop_overlay(crate::focus::Overlay::SenderPairing, tx);
        }
        (false, false) => {}
    }
}

fn decide(state: &mut State, allow: bool, tx: &mut Tx) {
    let Some(pairing) = state.window.sender_pairing.shown.clone() else {
        return;
    };
    let expected_profile_id = state.window.sender_pairing.expected_profile_id.clone();
    let prompt = &mut state.window.sender_pairing;
    if prompt.deciding {
        return;
    }
    prompt.deciding = true;
    prompt.refused = None;
    let answered = pairing.clone();
    state.ask(
        |request_id| SenderPairDecideMessage {
            request_id,
            pairing_id: pairing,
            allow,
            expected_profile_id: expected_profile_id.map(ProfileID::new),
            ..SenderPairDecideMessage::new()
        },
        move |state, answer, tx| {
            let prompt = &mut state.window.sender_pairing;
            if prompt.shown.as_deref() != Some(answered.as_str()) {
                return;
            }
            prompt.deciding = false;
            prompt.refused = answer.outcome().err();
            if prompt.refused.is_some() {
                let current = (!state.facts.profiles.selected.is_empty())
                    .then(|| state.facts.profiles.selected.clone());
                let profile_changed = allow && current != prompt.expected_profile_id;
                if profile_changed {
                    prompt.expected_profile_id = current;
                    tx.focus_and_reveal(DENY, true);
                }
                let at = if profile_changed {
                    Some(DENY.to_owned())
                } else {
                    tx.focused().map(str::to_owned)
                };
                attn_ui::blocks::show_refusal(
                    tx,
                    &format!("{KEY}.body"),
                    format!("{KEY}.error"),
                    at.as_deref(),
                );
            } else {
                tx.instant();
            }
        },
        tx,
    );
}

fn press_focused(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Enter || ev.mods != Mods::default() {
        return false;
    }
    let allow = match tx.focused() {
        Some(DENY) => false,
        Some(ALLOW) => true,
        _ => return false,
    };
    decide(state, allow, tx);
    true
}

fn profile_name(state: &State) -> Option<&str> {
    let profiles = &state.facts.profiles;
    let id = state
        .window
        .sender_pairing
        .expected_profile_id
        .as_deref()
        .unwrap_or(&profiles.selected);
    profiles
        .all
        .iter()
        .find(|p| p.id.as_str() == id)
        .map(|p| p.name.as_str())
}

pub(crate) fn view(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let Some(request) = waiting(state) else {
        return;
    };
    let prompt = &state.window.sender_pairing;
    let deciding = prompt.deciding;
    let profile = profile_name(state);
    let (title, lead, hint) = match request.kind {
        Some(attn_protocol::ClientKind::Mcp) => {
            let target = profile.map_or_else(
                || "the selected profile".to_owned(),
                |name| format!("profile “{name}”"),
            );
            (
                format!("Allow MCP client “{}”?", request.name),
                format!(
                    "This MCP client will have full access to the sessions and garden of {target}."
                ),
                "Check that the MCP client shows the same code.",
            )
        }
        _ => {
            let to_profile = profile.map_or_else(String::new, |name| {
                format!(", to the sessions of profile “{name}”")
            });
            (
                format!("Allow “{}” to send messages as you?", request.name),
                format!(
                    "This program will be able to send files and messages that agents receive as your own{to_profile}."
                ),
                "Check that the program shows the same code.",
            )
        }
    };
    let mut dialog = Dialog::new(KEY, title)
        .lead(lead)
        .click_outside(false)
        .on_key(press_focused)
        .on_close_tx(|_: &mut State, _: &mut Tx| {})
        .push(MatchCode::new(format!("{KEY}.match"), request.code.clone(), hint).build(t));
    if let Some(refused) = &prompt.refused {
        dialog = dialog.push(Notice::error(format!("{KEY}.error"), refused.clone()).build(t));
    }
    dialog
        .actions(
            Actions::new(format!("{KEY}.actions"))
                .then_end()
                .push(
                    Button::new("Deny")
                        .disabled(deciding)
                        .on_press(|state: &mut State, tx: &mut Tx| decide(state, false, tx))
                        .build(t)
                        .key(DENY),
                )
                .push(
                    Button::new("Allow")
                        .look(Look::Primary)
                        .disabled(deciding)
                        .on_press(|state: &mut State, tx: &mut Tx| decide(state, true, tx))
                        .build(t)
                        .key(ALLOW),
                ),
        )
        .build(t, layers);
}
