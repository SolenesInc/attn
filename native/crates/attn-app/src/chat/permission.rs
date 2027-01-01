use attn_client::Chat;
use attn_protocol::{ChatPermission, ChatPermissionMode, ChatPermissionModeMessage};
use attn_ui::Tokens;
use attn_ui::system::{Menu, Size, Trigger, TriggerLook, Type, words};
use rune::{El, Tx};
use rune_kit::{MenuItem, Placement};
use serde::Deserialize;

use super::talk::composer_key;
use crate::State;

pub(super) struct PermissionMenu {
    pub(super) session: String,
    key: String,
    anchor: String,
    placement: Placement,
}

impl PermissionMenu {
    pub(super) fn opens_from(&self, pane: &str) -> bool {
        self.anchor == chip_key(pane)
    }
}

pub(crate) fn label(mode: &ChatPermissionMode) -> &str {
    match mode {
        ChatPermissionMode::AcceptEdits => "Accept edits",
        ChatPermissionMode::Auto => "Auto",
        ChatPermissionMode::Yolo => "YOLO",
        ChatPermissionMode::Unrecognized(other) => other.as_str(),
    }
}

pub(crate) fn of(chat: &Chat) -> Option<ChatPermission> {
    ChatPermission::deserialize(chat.state()?.get("permission")?).ok()
}

pub(crate) fn has_a_choice(chat: &Chat) -> bool {
    of(chat).is_some_and(|permission| permission.modes.len() > 1)
}

pub(super) fn can_go_yolo(chat: &Chat) -> bool {
    of(chat).is_some_and(|permission| {
        permission.mode != ChatPermissionMode::Yolo
            && permission.modes.contains(&ChatPermissionMode::Yolo)
    })
}

fn chip_key(pane: &str) -> String {
    format!("tile.{pane}.chat.permission")
}

pub(super) fn chip(
    (pane, session): (&str, &str),
    chat: &Chat,
    open: bool,
    t: &Tokens,
) -> Option<El> {
    let permission = of(chat)?;
    let named = label(&permission.mode).to_owned();
    let ink = if permission.mode == ChatPermissionMode::Yolo {
        t.warning
    } else {
        t.text_primary
    };
    let said = words(named.clone(), Type::Body, ink)
        .single_line()
        .truncate()
        .shrink()
        .min_w(0.0);
    if permission.modes.len() < 2 {
        return Some(
            said.key(chip_key(pane))
                .role("group")
                .label(format!("Permission mode: {named}")),
        );
    }
    let (pane_owned, session_owned) = (pane.to_owned(), session.to_owned());
    Some(
        El::from(
            Trigger::new(chip_key(pane), "Permission mode", said)
                .look(TriggerLook::Quiet)
                .size(Size::Compact)
                .value(named)
                .open(open)
                .build(t, move |state: &mut State, tx: &mut Tx| {
                    toggle(state, &pane_owned, &session_owned, tx)
                }),
        )
        .description(crate::keymap::scoped_label(
            crate::keymap::ScopedCommand::ChatPermissionMode,
            attn_ui::platform(),
        )),
    )
}

pub(super) fn toggle(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    if state.window.desk.chats.permission_menu.is_some() {
        close(state, tx);
        return;
    }
    let composer = crate::focus::FocusReturn::Control {
        key: composer_key(pane),
        ring: false,
    };
    let menu = PermissionMenu {
        session: session.to_owned(),
        key: chip_key(pane),
        anchor: chip_key(pane),
        placement: Placement::TopStart,
    };
    show(state, menu, composer);
}

pub(crate) fn open_beside(state: &mut State, session: &str, anchor: String, tx: &Tx) {
    let menu = PermissionMenu {
        session: session.to_owned(),
        key: "chat.permission".to_owned(),
        anchor,
        placement: Placement::BottomStart,
    };
    show(state, menu, crate::focus::FocusReturn::from_tx(tx));
}

fn show(state: &mut State, menu: PermissionMenu, returns: crate::focus::FocusReturn) {
    let chats = &mut state.window.desk.chats;
    chats.permission_menu = Some(menu);
    chats.revision += 1;
    (state.window).push_overlay(crate::focus::Overlay::ChatPermission, returns);
}

fn close(state: &mut State, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    if chats.permission_menu.take().is_some() {
        chats.revision += 1;
        (state.window).pop_overlay(crate::focus::Overlay::ChatPermission, tx);
    }
}

pub(super) fn choose(state: &mut State, session: &str, mode: ChatPermissionMode, tx: &mut Tx) {
    let session_id = attn_protocol::SessionID::new(session);
    super::talk::act_or_refuse(
        state,
        session,
        "Could not change the mode",
        |request_id| ChatPermissionModeMessage {
            request_id,
            session_id,
            mode,
            ..ChatPermissionModeMessage::new()
        },
        |_, _| {},
        tx,
    );
}

pub(super) fn overlay(state: &State, menu: &PermissionMenu, t: &Tokens, layers: &mut Vec<El>) {
    let Some(permission) = state
        .facts
        .chats
        .get(&menu.session)
        .and_then(|chat| of(chat))
    else {
        return;
    };
    let items = permission.modes.iter().map(|mode| {
        let (session, picked) = (menu.session.clone(), mode.clone());
        MenuItem::new(label(mode))
            .key(format!("{}.{mode}", menu.key))
            .checked(*mode == permission.mode)
            .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                close(state, tx);
                choose(state, &session, picked.clone(), tx);
            })
    });
    items
        .fold(
            Menu::new(format!("{}.menu", menu.key), t)
                .label("Permission mode")
                .anchor(menu.anchor.clone())
                .placement(menu.placement)
                .open(true)
                .on_close_tx(close),
            Menu::item,
        )
        .build(layers);
}
