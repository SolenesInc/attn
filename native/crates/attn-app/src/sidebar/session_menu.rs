use attn_client::Facts;
use attn_protocol::{
    PhonesGetMessage, ReloadSessionMessage, Session, SessionID, SessionPushBell,
    SessionPushBellClearMessage, SessionPushBellSetMessage, UnregisterMessage,
};
use attn_ui::Tokens;
use attn_ui::system;
use rune::{El, Tx};
use rune_kit::{MenuItem, Placement};

use crate::State;
use crate::calendar::{clock, iso};
use crate::requests::Refused;
use crate::sidebar::queue::epoch_ms;

pub const MENU: &str = "session.menu";
const HOUR_MS: i64 = 60 * 60 * 1_000;

pub struct Menu {
    pub session: SessionID,
    pub name: String,
    pub under: String,
    pub tile: Option<(String, String)>,
    pub phones: bool,
    pub opened_ms: i64,
}

pub(crate) fn open(
    state: &mut State,
    session: &SessionID,
    name: String,
    under: String,
    tile: Option<(String, String)>,
    tx: &mut Tx,
) {
    let first = if chief_session(state, session).is_some() {
        "route"
    } else if member_of(state, session).is_some() {
        "member-details"
    } else {
        "priority"
    };
    if state.facts.phones.is_none()
        && crate::setting::on(&state.facts.settings, "phone_access_enabled")
    {
        let _ = state.daemon.send(&PhonesGetMessage::new());
    }
    if state.facts.sessions.iter().any(|s| {
        &s.id == session
            && s.push_bell
                .as_ref()
                .and_then(|b| b.until.as_ref())
                .is_some()
    }) {
        state.tick(tx);
    }
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state.window.open_overlay_focus(
        crate::focus::Overlay::SessionMenu,
        format!("{MENU}.{first}"),
        true,
        ret,
        tx,
    );
    state.window.session_menu = Some(Menu {
        session: session.clone(),
        name,
        under,
        tile,
        phones: false,
        opened_ms: state.window.now_ms,
    });
}

pub(crate) fn follow(state: &mut State) {
    let gone = state
        .window
        .session_menu
        .as_ref()
        .is_some_and(|menu| !state.facts.sessions.iter().any(|s| s.id == menu.session));
    if gone {
        state.window.session_menu = None;
        state
            .window
            .leave_overlay(crate::focus::Overlay::SessionMenu);
    }
}

fn chief_session(state: &State, session: &SessionID) -> Option<crate::chief::View> {
    crate::chief::view(state).filter(|c| {
        c.session.as_ref() == Some(session) || member_of(state, session) == Some(c.key.clone())
    })
}

fn member_of(state: &State, session: &SessionID) -> Option<String> {
    state
        .facts
        .sessions
        .iter()
        .find(|s| &s.id == session)?
        .crew_member
        .clone()
        .filter(|m| !m.is_empty())
}

fn target(state: &mut State) -> Option<Session> {
    let menu = state.window.session_menu.take()?;
    state
        .window
        .leave_overlay(crate::focus::Overlay::SessionMenu);
    state
        .facts
        .sessions
        .iter()
        .find(|s| s.id == menu.session)
        .cloned()
}

fn rename(state: &mut State, tx: &mut Tx) {
    if let Some(menu) = state.window.session_menu.take() {
        state
            .window
            .leave_overlay(crate::focus::Overlay::SessionMenu);
        super::rename::session(
            state,
            &menu.session,
            super::rename::Opener::Control(menu.under),
            tx,
        );
    }
}

/// A reload with no terminal of a usable size asks for this one, since the daemon needs a size
/// to restart an agent that has no live worker.
const FALLBACK_SIZE: (u16, u16) = (80, 24);
const MIN_COLS: u16 = 20;
const MIN_ROWS: u16 = 8;

fn reload(state: &mut State, tx: &mut Tx) {
    if let Some(session) = target(state) {
        reload_session(state, &session.id, tx);
    }
}

pub(crate) fn reload_session(state: &mut State, session: &SessionID, tx: &mut Tx) {
    if crate::outpost::refuse_unless_recoverable(state, session.as_str(), tx) {
        return;
    }
    let reload = match reload_message(state, session) {
        Ok(reload) => reload,
        Err(why) => {
            state
                .window
                .notify(format!("Failed to reload session: {why}"), tx);
            return;
        }
    };
    state.act_as(
        session.as_str().to_owned(),
        &reload,
        Refused::Prefixed("Failed to reload session"),
        |_, _, _| {},
        tx,
    );
}

/// Why the user cannot close `session`: a bot's chat closes only when the bot is removed, and
/// a crew member closes itself.
pub(crate) fn protected(facts: &Facts, session: &Session) -> Option<String> {
    if super::bots::enabled(facts)
        && let Some(bot_id) = session.bot.as_deref().filter(|b| !b.is_empty())
    {
        let name = if !session.label.is_empty() {
            session.label.as_str()
        } else {
            bot_id
        };
        return Some(format!(
            "{name}'s chat closes only when the bot is removed: attn bot remove {bot_id}"
        ));
    }
    let member = session.crew_member.as_deref().filter(|m| !m.is_empty())?;
    let name = session.crew_member_name.as_deref().unwrap_or(member);
    Some(format!(
        "{name} is protected — ask {name} to close to end its session."
    ))
}

/// A reload of `session` at its tile's size, answered by `reload_session_result` naming it.
pub(crate) fn reload_message(
    state: &mut State,
    session: &SessionID,
) -> Result<ReloadSessionMessage, String> {
    if let Some(why) = crate::outpost::unreachable(state, session.as_str()) {
        return Err(why);
    }
    let (cols, rows) = state
        .terminals
        .size(session.as_str())
        .filter(|&(cols, rows)| cols >= MIN_COLS && rows >= MIN_ROWS)
        .unwrap_or(FALLBACK_SIZE);
    Ok(ReloadSessionMessage {
        id: session.clone(),
        cols: i64::from(cols),
        rows: i64::from(rows),
        ..ReloadSessionMessage::new()
    })
}

fn close(state: &mut State, tx: &mut Tx) {
    if let Some(session) = target(state) {
        close_session(state, &session.id, tx);
    }
}

pub(crate) fn close_session(state: &mut State, session: &SessionID, tx: &mut Tx) {
    let Some(session) = state.facts.sessions.iter().find(|s| &s.id == session) else {
        return;
    };
    let session = session.clone();
    if crate::outpost::refuse_unless_recoverable(state, session.id.as_str(), tx) {
        return;
    }
    if let Some(why) = protected(&state.facts, &session) {
        state.window.notify(why, tx);
        return;
    }
    let sent = state.daemon.send(&UnregisterMessage {
        id: session.id.clone(),
        ..UnregisterMessage::new()
    });
    if sent.is_err() {
        state.window.notify(
            "Could not close that session: not connected to the daemon".into(),
            tx,
        );
        return;
    }
    super::actions::closing(state, &session.id, tx);
}

pub(crate) fn view(state: &State, t: &Tokens) -> Vec<El> {
    state
        .window
        .session_menu
        .as_ref()
        .map_or_else(Vec::new, |menu| actions(state, menu, t))
}

fn has_paired_phone(state: &State, profile_id: &str) -> bool {
    state.facts.phones.as_ref().as_ref().is_some_and(|phones| {
        phones
            .pairings
            .iter()
            .any(|p| p.profile_id.as_str() == profile_id)
    })
}

fn active_bell(session: &Session, now_ms: i64) -> Option<&SessionPushBell> {
    let bell = session.push_bell.as_ref()?;
    match bell.until.as_deref().and_then(epoch_ms) {
        Some(at) if at <= now_ms => None,
        _ => Some(bell),
    }
}

fn bell_summary(bell: &SessionPushBell) -> String {
    let label = match bell.level {
        attn_protocol::PhonePushLevel::All => "All",
        attn_protocol::PhonePushLevel::Attention => "Attention",
        attn_protocol::PhonePushLevel::None => "Muted",
        attn_protocol::PhonePushLevel::Unrecognized(ref other) => other.as_str(),
    };
    match bell.until.as_deref().and_then(epoch_ms) {
        Some(at) => format!("{label} · {}", clock(at)),
        None => label.to_owned(),
    }
}

fn set_bell(
    state: &mut State,
    session_id: SessionID,
    level: attn_protocol::PhonePushLevel,
    until_ms: Option<i64>,
    tx: &mut Tx,
) {
    state.window.session_menu = None;
    state
        .window
        .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
    let until = until_ms.map(iso);
    state.ask(
        |request_id| SessionPushBellSetMessage {
            session_id,
            level,
            until,
            request_id,
            ..SessionPushBellSetMessage::new()
        },
        |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                state
                    .window
                    .notify(format!("Failed to update phone notifications: {why}"), tx);
            }
        },
        tx,
    );
}

fn clear_bell(state: &mut State, session_id: SessionID, tx: &mut Tx) {
    state.window.session_menu = None;
    state
        .window
        .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
    state.ask(
        |request_id| SessionPushBellClearMessage {
            session_id,
            request_id,
            ..SessionPushBellClearMessage::new()
        },
        |state, answer, tx| {
            if let Err(why) = answer.outcome() {
                state
                    .window
                    .notify(format!("Failed to update phone notifications: {why}"), tx);
            }
        },
        tx,
    );
}

fn phone_notifications_menu(
    state: &State,
    menu: &Menu,
    session: Option<&Session>,
    t: &Tokens,
) -> Vec<El> {
    let bell = session.and_then(|s| active_bell(s, state.window.now_ms));
    let id = menu.session.clone();
    let opened = menu.opened_ms;
    let mut kit_menu = attn_ui::system::Menu::of_row(format!("{MENU}.phones"), t)
        .anchor(menu.under.clone())
        .placement(Placement::BottomEnd)
        .min_width(216.0)
        .label(format!("Phone notifications for {}", menu.name))
        .open(true)
        .on_close_tx(|state: &mut State, tx: &mut Tx| {
            state.window.session_menu = None;
            state
                .window
                .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
        })
        .group_label("PHONE NOTIFICATIONS");
    let level_item =
        |key: &str, label: &str, level: attn_protocol::PhonePushLevel, detail: Option<String>| {
            let session_id = id.clone();
            let mut entry = MenuItem::new(label)
                .key(format!("{MENU}.phones.{key}"))
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    set_bell(state, session_id.clone(), level.clone(), None, tx);
                });
            if let Some(detail) = detail {
                entry = entry.badge(detail);
            }
            entry
        };
    let active_detail = |target: attn_protocol::PhonePushLevel| {
        bell.filter(|b| b.level == target).map(|b| {
            b.until
                .as_deref()
                .and_then(epoch_ms)
                .map_or_else(|| "Active".to_owned(), clock)
        })
    };
    let id_1h = id.clone();
    let id_4h = id.clone();
    kit_menu = kit_menu
        .item(level_item(
            "all",
            "All",
            attn_protocol::PhonePushLevel::All,
            active_detail(attn_protocol::PhonePushLevel::All),
        ))
        .item(level_item(
            "attention",
            "Attention only",
            attn_protocol::PhonePushLevel::Attention,
            active_detail(attn_protocol::PhonePushLevel::Attention),
        ))
        .item(
            MenuItem::new("Mute 1h")
                .key(format!("{MENU}.phones.mute-1h"))
                .badge(clock(opened + HOUR_MS))
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    set_bell(
                        state,
                        id_1h.clone(),
                        attn_protocol::PhonePushLevel::None,
                        Some(opened + HOUR_MS),
                        tx,
                    );
                }),
        )
        .item(
            MenuItem::new("Mute 4h")
                .key(format!("{MENU}.phones.mute-4h"))
                .badge(clock(opened + 4 * HOUR_MS))
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    set_bell(
                        state,
                        id_4h.clone(),
                        attn_protocol::PhonePushLevel::None,
                        Some(opened + 4 * HOUR_MS),
                        tx,
                    );
                }),
        )
        .item(level_item(
            "mute",
            "Mute",
            attn_protocol::PhonePushLevel::None,
            active_detail(attn_protocol::PhonePushLevel::None),
        ));
    if bell.is_some() {
        let reset_id = id.clone();
        kit_menu = kit_menu.separator().item(
            MenuItem::new("Reset")
                .key(format!("{MENU}.phones.reset"))
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    clear_bell(state, reset_id.clone(), tx);
                }),
        );
    }
    kit_menu = kit_menu.separator().item(
        MenuItem::new("Back")
            .key(format!("{MENU}.phones.back"))
            .on_select_tx(|state: &mut State, tx: &mut Tx| {
                if let Some(menu) = &mut state.window.session_menu {
                    menu.phones = false;
                }
                tx.focus_and_reveal(format!("{MENU}.phones"), true);
            }),
    );
    let mut layer = Vec::new();
    kit_menu.build(&mut layer);
    layer
}

fn actions(state: &State, menu: &Menu, t: &Tokens) -> Vec<El> {
    let session = state.facts.sessions.iter().find(|s| s.id == menu.session);
    if menu.phones {
        return phone_notifications_menu(state, menu, session, t);
    }
    let priority = session.is_some_and(|s| s.priority == Some(true));
    let chief = session.is_some_and(|s| s.chief_of_staff == Some(true));
    let runs_as_a_bot = session.is_some_and(|s| super::bots::runs_as_a_bot(&state.facts, s));
    let item = |id: &str, glyph: attn_ui::Glyph, label: &str| {
        MenuItem::new(label)
            .key(format!("{MENU}.{id}"))
            .lead(system::menu_mark(glyph, t))
    };
    let id = menu.session.clone();
    let priority_label = if priority {
        "Unmark priority"
    } else {
        "Mark priority"
    };
    let chief_slot = chief_session(state, &menu.session);
    let member = chief_slot
        .as_ref()
        .map(|c| c.key.clone())
        .or_else(|| member_of(state, &menu.session));
    let mut kit_menu = attn_ui::system::Menu::of_row(MENU, t)
        .anchor(menu.under.clone())
        .placement(Placement::BottomEnd)
        .min_width(190.0)
        .label(format!("Actions for {}", menu.name))
        .open(true)
        .on_close_tx(|state: &mut State, tx: &mut Tx| {
            state.window.session_menu = None;
            state
                .window
                .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
        });
    if chief_slot.is_some() {
        kit_menu = kit_menu.item(
            MenuItem::new("Harness and model…")
                .key(format!("{MENU}.route"))
                .on_select_tx(|state: &mut State, tx: &mut Tx| {
                    state.window.session_menu = None;
                    state
                        .window
                        .leave_overlay(crate::focus::Overlay::SessionMenu);
                    crate::chief::edit(state, tx);
                }),
        );
    }
    if let Some(member) = member.clone() {
        let is_chief = chief_slot.is_some();
        let label = if is_chief {
            "Edit charter"
        } else {
            "Member details"
        };
        kit_menu = kit_menu
            .item(
                item("member-details", (&attn_ui::icon::CHIEF).into(), label).on_select_tx(
                    move |state: &mut State, tx: &mut Tx| {
                        let opener = state.window.session_menu.take().map(|m| m.under);
                        state
                            .window
                            .leave_overlay(crate::focus::Overlay::SessionMenu);
                        if is_chief {
                            super::crew::charter(state, &member, opener, tx);
                        } else {
                            super::crew::details(state, &member, opener, tx);
                        }
                    },
                ),
            )
            .separator();
    }
    kit_menu = kit_menu
        .item(
            item("priority", (&attn_ui::icon::FLAG).into(), priority_label).on_select_tx(
                move |state: &mut State, tx: &mut Tx| {
                    state.window.session_menu = None;
                    state
                        .window
                        .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
                    super::actions::set_priority(state, &id, !priority);
                },
            ),
        )
        .item(
            item("rename", (&attn_ui::icon::PENCIL).into(), "Rename session").on_select_tx(rename),
        );
    if let Some((desktop, leaf)) = menu
        .tile
        .clone()
        .or_else(|| super::pane_of(state, &menu.session))
    {
        kit_menu = kit_menu.item(
            item(
                "move",
                (&attn_ui::icon::OVERVIEW).into(),
                "Move to desktop…",
            )
            .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                state.window.session_menu = None;
                state
                    .window
                    .leave_overlay(crate::focus::Overlay::SessionMenu);
                crate::palette::open_move_to_desktop(state, desktop.clone(), leaf.clone(), tx);
            }),
        );
    }
    if let Some(session) = session {
        let bell = active_bell(session, state.window.now_ms);
        if has_paired_phone(state, session.profile_id.as_str()) || bell.is_some() {
            let glyph: attn_ui::Glyph =
                if bell.is_some_and(|b| b.level == attn_protocol::PhonePushLevel::None) {
                    attn_ui::glyph::BELL_SLASH.into()
                } else {
                    (&attn_ui::icon::BELL).into()
                };
            let mut phones_item = item("phones", glyph, "Phone notifications…").on_select_tx(
                |state: &mut State, tx: &mut Tx| {
                    state.tick(tx);
                    let now_ms = state.window.now_ms;
                    if let Some(menu) = &mut state.window.session_menu {
                        menu.phones = true;
                        menu.opened_ms = now_ms;
                    }
                    tx.focus_and_reveal(format!("{MENU}.phones.all"), true);
                },
            );
            if let Some(bell) = bell {
                phones_item = phones_item.badge(bell_summary(bell));
            }
            kit_menu = kit_menu.item(phones_item);
        }
    }
    kit_menu = kit_menu
        .separator()
        .item(item("reload", attn_ui::glyph::RELOAD.into(), "Reload session").on_select_tx(reload));
    if let Some(slot) = &chief_slot {
        kit_menu = kit_menu.item(
            item(
                "ask-close",
                (&attn_ui::icon::MOON).into(),
                &format!("Ask {} to close", slot.name),
            )
            .on_select_tx(|state: &mut State, tx: &mut Tx| {
                state.window.session_menu = None;
                state
                    .window
                    .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
                crate::chief::close(state, tx);
            }),
        );
    } else if !chief {
        if let Some(member_id) = member.clone() {
            let member_name = crate::crew::members(state)
                .into_iter()
                .find(|m| m.id == member_id)
                .map(|m| m.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| crate::asks::crew_display_name(&member_id));
            kit_menu = kit_menu.item(
                item(
                    "ask-close",
                    (&attn_ui::icon::MOON).into(),
                    &format!("Ask {member_name} to close"),
                )
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    state.window.session_menu = None;
                    state
                        .window
                        .pop_overlay(crate::focus::Overlay::SessionMenu, tx);
                    crate::crew::ask_to_close(state, &member_id, tx);
                }),
            );
        }
        if !runs_as_a_bot {
            kit_menu = kit_menu.item(
                item("close", attn_ui::glyph::TIMES.into(), "Close session").on_select_tx(close),
            );
        }
    }
    let mut layer = Vec::new();
    kit_menu.build(&mut layer);
    layer
}
