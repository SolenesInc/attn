use attn_client::Desktop;
use attn_protocol::{
    ForkOfferDismissMessage, ForkOfferOpenMessage, Harness, ProfileActionResultMessage, Session,
    SessionID,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Notice};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use rune::Tx;

use crate::State;
use crate::requests::Refused;

pub(super) fn offers(
    sessions: &[Session],
    desktops: &[Desktop],
    harnesses: &[Harness],
) -> Vec<(SessionID, String)> {
    sessions
        .iter()
        .filter_map(|fork| {
            let original = offered(fork, desktops)?;
            let named = sessions
                .iter()
                .find(|s| &s.id == original)
                .map(|s| crate::sidebar::model::display_name(s, harnesses))
                .map_or_else(
                    || "an earlier conversation".to_owned(),
                    |name| format!("“{name}”"),
                );
            Some((fork.id.clone(), named))
        })
        .collect()
}

pub(crate) fn offered<'a>(fork: &'a Session, desktops: &[Desktop]) -> Option<&'a SessionID> {
    let original = fork.fork_offer.as_ref().filter(|id| !id.is_empty())?;
    let shown = desktops
        .iter()
        .any(|d| d.panes.iter().any(|p| p.session_id == original.as_str()));
    (!shown).then_some(original)
}

pub(super) fn notice(fork: &SessionID, named: &str, t: &Tokens) -> Block {
    let (opened, dismissed) = (fork.clone(), fork.clone());
    let open_original = Button::new("Open original beside this")
        .look(Look::Plain)
        .size(Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| open(state, &opened, tx))
        .build(t)
        .key(format!("session.{fork}.fork-offer.open"));
    let dismiss_offer = icon_button(
        format!("session.{fork}.fork-offer.dismiss"),
        "Dismiss fork offer",
        attn_ui::glyph::TIMES,
        IconSize::Regular,
    )
    .on_press(move |state: &mut State| dismiss(state, &dismissed))
    .build(t);
    Notice::info(
        format!("session.{fork}.fork-offer"),
        format!("Forked from {named}."),
    )
    .action(
        Inline::joined()
            .child(open_original.into())
            .child(dismiss_offer.into()),
    )
    .build(t)
}

pub(crate) fn open(state: &mut State, fork: &SessionID, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let fork = fork.clone();
        let update = move |state: &mut State, tx: &mut Tx| open(state, &fork, tx);
        crate::desktop::to_main(state, Box::new(update));
        crate::frame::raise_main();
        return;
    }
    let before = tx.focused().map(str::to_owned);
    let act = crate::acts::Act::of(tx);
    state.act(
        |request_id| ForkOfferOpenMessage {
            request_id,
            session_id: fork.clone(),
            ..ForkOfferOpenMessage::new()
        },
        Refused::Prefixed("Could not open the original"),
        move |state, reply, tx| {
            let Some(result) = reply.parse::<ProfileActionResultMessage>() else {
                return;
            };
            let Some(pane) = result.pane_id.filter(|id| !id.is_empty()) else {
                return;
            };
            let Some(desktop) = result
                .desktops
                .iter()
                .flatten()
                .find(|d| d.panes.iter().any(|p| p.pane_id == pane))
                .map(|d| d.id.clone())
            else {
                return;
            };
            let moved = act.is_past() && tx.focused().is_some_and(|f| Some(f) != before.as_deref());
            crate::desktop::reveal_leaf(state, &desktop, &pane, !moved, tx);
        },
        tx,
    );
}

pub(crate) fn dismiss(state: &State, fork: &SessionID) {
    let _ = state.daemon.send(&ForkOfferDismissMessage {
        session_id: fork.clone(),
        ..ForkOfferDismissMessage::new()
    });
}
