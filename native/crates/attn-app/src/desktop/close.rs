use attn_client::Desktop;
use attn_protocol::DesktopCloseMessage;
use attn_ui::blocks::Actions;
use attn_ui::system::{Button, Look};
use attn_ui::{Dialog, Tokens};
use rune::{El, Tx};

use crate::State;
use crate::requests::Refused;
use crate::shell::Layer;
use crate::sidebar::model;

#[derive(Clone, Debug)]
pub(crate) struct Closing {
    desktop_id: String,
    revision: i64,
    title: String,
}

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
    let profile: Vec<Desktop> = state
        .facts
        .desktops
        .iter()
        .filter(|d| d.profile_id == desktop.profile_id)
        .cloned()
        .collect();
    state.window.closing_desktop = Some(Closing {
        title: model::desktop_title(&desktop, &profile),
        desktop_id: desktop.id.clone(),
        revision: desktop.revision,
    });
    state.window.open_layer(Layer::CloseDesktop);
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

fn cancel(state: &mut State, tx: &mut Tx) {
    state.window.closing_desktop = None;
    crate::focus::close_layer(state, Layer::CloseDesktop, tx);
}

fn confirm(state: &mut State, tx: &mut Tx) {
    let Some(closing) = state.window.closing_desktop.take() else {
        return;
    };
    cancel(state, tx);
    send(state, closing.desktop_id, closing.revision, tx);
}

pub(crate) fn view(state: &State, t: &Tokens) -> Vec<El> {
    let Some(closing) = state.window.closing_desktop.as_ref() else {
        return Vec::new();
    };
    let mut layer = Vec::new();
    Dialog::new("close_desktop", format!("Close {}?", closing.title))
        .lead("Close this desktop and everything inside it?")
        .on_close_tx(cancel)
        .actions(
            Actions::new("close_desktop.actions")
                .then_end()
                .push(
                    El::from(
                        Button::new("Cancel")
                            .on_press(cancel)
                            .build(t)
                            .key("close_desktop.cancel"),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new("Close desktop")
                        .look(Look::Primary)
                        .on_press(confirm)
                        .build(t)
                        .key("close_desktop.confirm"),
                ),
        )
        .build(t, &mut layer);
    layer
}
