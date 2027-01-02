use attn_client::Desktop;
use attn_protocol::DesktopCloseMessage;
use rune::Tx;

use crate::State;
use crate::dialog::{self, Dialog};
use crate::focus::FocusReturn;
use crate::requests::Refused;
use crate::sidebar::model;

pub(crate) fn request(state: &mut State, desktop_id: &str, tx: &mut Tx) {
    let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == desktop_id) else {
        return;
    };
    if desktop.is_home() {
        return;
    }
    let protected: Vec<String> = desktop
        .panes
        .iter()
        .filter_map(|pane| {
            let session = state
                .facts
                .sessions
                .iter()
                .find(|s| s.id.as_str() == pane.session_id)?;
            crate::sidebar::session_menu::protected(&state.facts, session)
                .is_some()
                .then(|| model::display_name(session, &state.facts.harnesses))
        })
        .collect();
    let sessions: Vec<String> = desktop.panes.iter().map(|p| p.session_id.clone()).collect();
    if sessions
        .iter()
        .any(|s| crate::outpost::refuse_unless_recoverable(state, s, tx))
    {
        return;
    }
    let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == desktop_id) else {
        return;
    };
    if !protected.is_empty() {
        let names = protected.join(", ");
        state.window.notify(
            format!("Cannot close desktop: move these protected sessions first: {names}."),
            tx,
        );
        return;
    }
    let holds_leaves = desktop.tree().is_some();
    let desktop = desktop.clone();
    if !holds_leaves {
        send(state, desktop.id.clone(), desktop.revision, tx);
        return;
    }
    if let Some(layer) = state.window.layer() {
        crate::focus::close_layer(state, layer, tx);
    }
    let (id, closes, revision) = (desktop.id.clone(), desktop.id.clone(), desktop.revision);
    dialog::open(
        state,
        FocusReturn::Modal,
        move |state| closing(state, &id),
        move |state, answer, tx| {
            if answer.is_some() {
                send(state, closes, revision, tx);
            }
        },
        tx,
    );
}

fn closing(state: &State, id: &str) -> Option<Dialog> {
    let desktop = state.facts.desktops.iter().find(|d| d.id == id)?;
    let profile: Vec<Desktop> = (state.facts.desktops.iter())
        .filter(|d| d.profile_id == desktop.profile_id)
        .cloned()
        .collect();
    let title = model::desktop_title(desktop, &profile);
    Some(
        Dialog::confirm(format!("Close {title}?"), "Close desktop")
            .text("Close this desktop and everything inside it?"),
    )
}

fn send(state: &mut State, desktop_id: String, expected_revision: i64, tx: &mut Tx) {
    state.act(
        |request_id| DesktopCloseMessage {
            request_id,
            desktop_id,
            expected_revision,
            ..DesktopCloseMessage::new()
        },
        Refused::Bare,
        |_, _, _| {},
        tx,
    );
}
